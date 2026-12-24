package io.github.localdesktop;

import android.Manifest;
import android.app.Activity;
import android.app.Dialog;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.os.Build;
import android.os.Bundle;
import android.text.TextUtils;
import android.util.Log;
import android.util.Range;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.Surface;
import android.view.View;
import android.view.Window;
import android.widget.Button;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.SocketException;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.List;

/**
 * Coordinates Android-side Wireless Display components:
 * <ul>
 *   <li>Hardware H.264 {@link MediaCodec} surface encoder fed by a private {@link VirtualDisplay}, which {@link ExternalDisplay} shows the desktop on</li>
 *   <li>Pairing dialog with scannable QR code, LAN/hotspot URLs, and 6-digit PIN</li>
 *   <li>Foreground service updates ({@link WirelessDisplayService})</li>
 *   <li>The settings of {@link SettingsActivity} (which runs in its own {@code :settings} process)</li>
 * </ul>
 */
public final class WirelessDisplay {
    private static final String TAG = "WirelessDisplay";
    private static final int DEFAULT_PORT = 8080;
    static final String ACTION_SETTINGS_CHANGED = "io.github.localdesktop.WIRELESS_SETTINGS_CHANGED";

    static {
        System.loadLibrary("localdesktop");
    }

    private static final Object ENCODER_LOCK = new Object();

    /** Null until the desktop is on screen. */
    static volatile Activity activity;
    /** Whether the settings said to start with the desktop, the last time we looked. */
    private static boolean startsWithDesktop;
    /** Asked for before the desktop was there. */
    static boolean opensWithDesktop;

    // Last status published by Rust.
    static volatile boolean running;
    static volatile boolean clientConnected;
    static volatile boolean audioActive;
    static volatile String pairingPin = "";
    private static volatile int serverPort;
    private static volatile int streamWidth;
    private static volatile int streamHeight;

    // Hardware H.264 encoder state.
    private static MediaCodec videoCodec;
    private static Surface videoSurface;
    private static VirtualDisplay virtualDisplay;
    private static Thread videoDrainThread;
    private static volatile boolean encoderRunning;
    private static byte[] cachedSpsPps;

    // Pairing dialog (when currently shown).
    private static PairingDialog pairingDialog;

    private static final BroadcastReceiver SETTINGS_RECEIVER = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            boolean wanted = startsWithDesktop(context);
            // Leaving the settings page also ends up here when nothing changed.
            if (wanted == startsWithDesktop) {
                return;
            }
            startsWithDesktop = wanted;
            if (wanted) {
                open(activity);
            } else {
                nativeStop();
            }
        }
    };

    private WirelessDisplay() {}

    private static boolean startsWithDesktop(Context context) {
        return SettingsActivity.preferences(context).getBoolean("wireless_display", false);
    }

    /** The desktop is on screen, for the first time or again. */
    static void bindActivity(final Activity act) {
        act.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (activity != null) {
                    return;
                }
                activity = act;
                IntentFilter filter = new IntentFilter(ACTION_SETTINGS_CHANGED);
                if (Build.VERSION.SDK_INT >= 33) {
                    act.registerReceiver(SETTINGS_RECEIVER, filter, Context.RECEIVER_NOT_EXPORTED);
                } else {
                    act.registerReceiver(SETTINGS_RECEIVER, filter);
                }
                startsWithDesktop = startsWithDesktop(act);
                if (opensWithDesktop) {
                    opensWithDesktop = false;
                    open(act);
                } else if (startsWithDesktop) {
                    start(act);
                }
            }
        });
    }

    /** Turn it on if it isn't, and show how to connect. */
    static void open(final Activity act) {
        act.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                start(act);
                showPairingDialog(act);
            }
        });
    }

    private static void start(Activity act) {
        if (running) {
            return;
        }
        SharedPreferences settings = SettingsActivity.preferences(act);
        nativeStart(parsePort(settings.getString("wireless_port", "")),
                settings.getBoolean("wireless_audio", true));
        // For the notification with the address and the PIN.
        String permission = Manifest.permission.POST_NOTIFICATIONS;
        if (Build.VERSION.SDK_INT >= 33
                && act.checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
            act.requestPermissions(new String[] {permission}, 0);
        }
    }

    private static int parsePort(String raw) {
        try {
            int port = Integer.parseInt(raw.trim());
            return port >= 1024 && port <= 65535 ? port : DEFAULT_PORT;
        } catch (NumberFormatException e) {
            return DEFAULT_PORT;
        }
    }

    static String streamSize() {
        return streamWidth + "×" + streamHeight;
    }

    static void showPairingDialog(final Activity act) {
        if (act.isFinishing() || (pairingDialog != null && pairingDialog.isShowing())) {
            return;
        }
        pairingDialog = new PairingDialog(act);
        pairingDialog.show();
    }

    static void onStatusChanged(
            final Activity act,
            boolean isRunning,
            int port,
            String pin,
            boolean isConnected,
            int width,
            int height,
            boolean isAudioActive) {
        final boolean justConnected = !clientConnected && isConnected;
        running = isRunning;
        serverPort = port;
        pairingPin = pin;
        clientConnected = isConnected;
        streamWidth = width;
        streamHeight = height;
        audioActive = isAudioActive;

        act.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                // The latest status, which can be newer than the one that led here.
                WirelessDisplayService.update(act);
                if (pairingDialog != null && pairingDialog.isShowing()) {
                    if (!running || justConnected) {
                        pairingDialog.dismiss();
                    } else {
                        pairingDialog.refresh();
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------------------
    // Hardware H.264 Surface MediaCodec Encoder
    // ------------------------------------------------------------------------

    public static void startEncoder(Activity act, int width, int height, int densityDpi, int fps) {
        synchronized (ENCODER_LOCK) {
            stopEncoderLocked();

            MediaCodec codec = null;
            try {
                // Android lists the hardware's encoders before its own.
                codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);

                // Clamp & align to the device encoder's actual VideoCapabilities.
                try {
                    MediaCodecInfo.CodecCapabilities caps =
                            codec.getCodecInfo().getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_AVC);
                    MediaCodecInfo.VideoCapabilities vcaps = caps != null ? caps.getVideoCapabilities() : null;
                    if (vcaps != null) {
                        Range<Integer> widths = vcaps.getSupportedWidths();
                        Range<Integer> heights = vcaps.getSupportedHeights();
                        int wAlign = Math.max(16, vcaps.getWidthAlignment());
                        int hAlign = Math.max(8, vcaps.getHeightAlignment());
                        width = align(width, wAlign, widths.getLower(), Math.min(widths.getUpper(), 3840));
                        height = align(height, hAlign, heights.getLower(), Math.min(heights.getUpper(), 2160));
                        if (!vcaps.isSizeSupported(width, height)) {
                            // Fall back to safe 1080p or 720p if the aspect ratio exceeds capabilities.
                            if (vcaps.isSizeSupported(1920, 1080)) {
                                width = 1920;
                                height = 1080;
                            } else {
                                width = 1280;
                                height = 720;
                            }
                        }
                    }
                } catch (Throwable ignored) {}

                int bitrate = bitrateFor(width, height, fps);
                configureVideoCodec(codec, width, height, fps, bitrate);

                Surface inputSurface = codec.createInputSurface();
                codec.start();

                cachedSpsPps = null;
                videoCodec = codec;
                videoSurface = inputSurface;
                encoderRunning = true;

                final MediaCodec activeCodec = codec;
                videoDrainThread = new Thread(new Runnable() {
                    @Override
                    public void run() {
                        drainVideoLoop(activeCodec);
                    }
                }, "wireless-h264-drain");
                videoDrainThread.start();

                Log.i(TAG, "Started H.264 encoder (" + codec.getName() + ") "
                        + width + "x" + height + "@" + fps + "fps " + (bitrate / 1000) + "kbps");

                nativeOnResolution(width, height);
                virtualDisplay = ((DisplayManager) act.getSystemService(Context.DISPLAY_SERVICE))
                        .createVirtualDisplay("Local Desktop", width, height, densityDpi, inputSurface,
                                DisplayManager.VIRTUAL_DISPLAY_FLAG_PRESENTATION
                                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY);
            } catch (Throwable t) {
                Log.e(TAG, "Failed to start H.264 MediaCodec encoder", t);
                if (codec != null) {
                    try { codec.release(); } catch (Throwable ignored) {}
                }
                stopEncoderLocked();
            }
        }
    }

    public static void stopEncoder(final Activity act) {
        synchronized (ENCODER_LOCK) {
            stopEncoderLocked();
        }
    }

    private static void stopEncoderLocked() {
        if (virtualDisplay != null) {
            virtualDisplay.release();
            virtualDisplay = null;
        }
        encoderRunning = false;
        if (videoCodec != null) {
            try {
                videoCodec.signalEndOfInputStream();
            } catch (Throwable ignored) {}
            try {
                videoCodec.stop();
            } catch (Throwable ignored) {}
            try {
                videoCodec.release();
            } catch (Throwable ignored) {}
            videoCodec = null;
        }
        if (videoDrainThread != null && videoDrainThread != Thread.currentThread()) {
            try {
                videoDrainThread.join(500);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
            videoDrainThread = null;
        }
        if (videoSurface != null) {
            try {
                videoSurface.release();
            } catch (Throwable ignored) {}
            videoSurface = null;
        }
        cachedSpsPps = null;
    }

    public static void requestKeyFrame(Activity act) {
        synchronized (ENCODER_LOCK) {
            if (!encoderRunning || videoCodec == null) {
                return;
            }
            try {
                Bundle params = new Bundle();
                params.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                videoCodec.setParameters(params);
            } catch (Throwable t) {
                Log.d(TAG, "requestKeyFrame failed", t);
            }
        }
    }

    private static void configureVideoCodec(
            MediaCodec codec, int width, int height, int fps, int bitrate) {
        MediaFormat format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        format.setInteger(MediaFormat.KEY_BIT_RATE, bitrate);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2);
        // Re-emit static desktop frames every 100 ms so browsers stay responsive when idle.
        format.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L);
        if (Build.VERSION.SDK_INT >= 29) {
            format.setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps);
            format.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
        }
        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
    }

    private static int bitrateFor(int width, int height, int fps) {
        long pixelsPerSec = (long) width * (long) height * (long) fps;
        if (pixelsPerSec >= 3840L * 2160L * 24L) {
            return 14_000_000;
        }
        if (pixelsPerSec >= 2560L * 1440L * 30L) {
            return 10_000_000;
        }
        if (pixelsPerSec >= 1920L * 1080L * 30L) {
            return 6_000_000;
        }
        return 3_500_000;
    }

    private static int align(int value, int alignment, int min, int max) {
        int clamped = Math.max(min, Math.min(max, value));
        int aligned = (clamped / alignment) * alignment;
        return Math.max(min, Math.min(max, aligned));
    }

    private static void drainVideoLoop(MediaCodec codec) {
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        while (encoderRunning) {
            int outIndex;
            try {
                outIndex = codec.dequeueOutputBuffer(info, 50_000);
            } catch (Throwable t) {
                if (encoderRunning) {
                    Log.w(TAG, "H.264 dequeueOutputBuffer exited", t);
                }
                break;
            }
            if (outIndex < 0) {
                continue;
            }
            try {
                ByteBuffer buf = codec.getOutputBuffer(outIndex);
                if (buf != null && info.size > 0) {
                    buf.position(info.offset);
                    buf.limit(info.offset + info.size);
                    byte[] payload = new byte[info.size];
                    buf.get(payload);

                    boolean isConfig = (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                    boolean isKey = (info.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0;
                    if (isConfig) {
                        cachedSpsPps = payload;
                    } else {
                        if (isKey && cachedSpsPps != null) {
                            byte[] combined = new byte[cachedSpsPps.length + payload.length];
                            System.arraycopy(cachedSpsPps, 0, combined, 0, cachedSpsPps.length);
                            System.arraycopy(payload, 0, combined, cachedSpsPps.length, payload.length);
                            payload = combined;
                        }
                        nativeOnEncodedVideo(payload, info.presentationTimeUs, isKey);
                    }
                }
            } catch (Throwable t) {
                if (encoderRunning) {
                    Log.w(TAG, "H.264 output drain error", t);
                }
            } finally {
                try {
                    codec.releaseOutputBuffer(outIndex, false);
                } catch (Throwable ignored) {}
            }
        }
    }

    // ------------------------------------------------------------------------
    // Addresses to open on the other device
    // ------------------------------------------------------------------------

    /** The most likely one first. */
    static List<String> urls() {
        List<String> urls = new ArrayList<String>();
        try {
            List<NetworkInterface> interfaces = Collections.list(NetworkInterface.getNetworkInterfaces());
            Collections.sort(interfaces, new Comparator<NetworkInterface>() {
                @Override
                public int compare(NetworkInterface a, NetworkInterface b) {
                    return Integer.compare(priority(a.getName()), priority(b.getName()));
                }
            });
            for (NetworkInterface it : interfaces) {
                for (InetAddress address : Collections.list(it.getInetAddresses())) {
                    if (address instanceof Inet4Address
                            && !address.isLoopbackAddress() && !address.isLinkLocalAddress()) {
                        urls.add("http://" + address.getHostAddress() + ":" + serverPort);
                    }
                }
            }
        } catch (SocketException | NullPointerException e) {
            // Older versions of Android also fail in the second way, while an interface goes away.
            Log.w(TAG, "Failed to list the network interfaces", e);
        }
        return urls;
    }

    private static int priority(String name) {
        if (name.startsWith("wlan") || name.startsWith("swlan") || name.startsWith("ap")) {
            return 0;
        }
        if (name.startsWith("eth")) {
            return 1;
        }
        if (name.startsWith("rndis") || name.startsWith("usb")) {
            return 2;
        }
        if (name.startsWith("tun") || name.startsWith("rmnet") || name.startsWith("ccmni")) {
            return 9;
        }
        return 5;
    }

    private static Bitmap renderQrBitmap(String content, int targetPx) {
        byte[] packed = nativeGetQrMatrix(content);
        if (packed == null || packed.length < 3) {
            return null;
        }
        int width = ((packed[0] & 0xFF) << 8) | (packed[1] & 0xFF);
        if (width <= 0 || packed.length < 2 + width * width) {
            return null;
        }
        int quiet = 4;
        int totalModules = width + quiet * 2;
        int scale = Math.max(2, targetPx / totalModules);
        int imgSize = totalModules * scale;
        int[] pixels = new int[imgSize * imgSize];
        java.util.Arrays.fill(pixels, Color.WHITE);

        for (int y = 0; y < width; y++) {
            for (int x = 0; x < width; x++) {
                if (packed[2 + y * width + x] != 0) {
                    int px0 = (x + quiet) * scale;
                    int py0 = (y + quiet) * scale;
                    for (int dy = 0; dy < scale; dy++) {
                        int row = (py0 + dy) * imgSize + px0;
                        for (int dx = 0; dx < scale; dx++) {
                            pixels[row + dx] = Color.BLACK;
                        }
                    }
                }
            }
        }
        return Bitmap.createBitmap(pixels, imgSize, imgSize, Bitmap.Config.ARGB_8888);
    }

    // ------------------------------------------------------------------------
    // Pairing QR & PIN Dialog
    // ------------------------------------------------------------------------

    private static final class PairingDialog extends Dialog {
        private TextView statusView;
        private ImageView qrView;
        private TextView urlView;
        private TextView pinView;
        private Button disconnectBtn;

        PairingDialog(Activity activity) {
            super(activity);
        }

        @Override
        protected void onCreate(Bundle savedInstanceState) {
            requestWindowFeature(Window.FEATURE_NO_TITLE);
            super.onCreate(savedInstanceState);

            LinearLayout root = new LinearLayout(getContext());
            root.setOrientation(LinearLayout.VERTICAL);
            root.setPadding(dp(20), dp(20), dp(20), dp(18));
            GradientDrawable bg = new GradientDrawable();
            bg.setColor(0xFF1B2125);
            bg.setCornerRadius(dp(8));
            bg.setStroke(dp(1), 0xFF374046);
            root.setBackground(bg);

            TextView title = new TextView(getContext());
            title.setText("Wireless display");
            title.setTextColor(0xFFE8EDF0);
            title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
            title.setTypeface(Typeface.DEFAULT_BOLD);
            root.addView(title);

            statusView = new TextView(getContext());
            statusView.setTextColor(0xFF9DA9B0);
            statusView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
            statusView.setPadding(0, dp(4), 0, dp(14));
            root.addView(statusView);

            qrView = new ImageView(getContext());
            LinearLayout.LayoutParams qrLp = new LinearLayout.LayoutParams(dp(200), dp(200));
            qrLp.gravity = Gravity.CENTER_HORIZONTAL;
            qrLp.bottomMargin = dp(12);
            qrView.setLayoutParams(qrLp);
            qrView.setScaleType(ImageView.ScaleType.FIT_CENTER);
            root.addView(qrView);

            urlView = new TextView(getContext());
            urlView.setTextColor(0xFF55E06C);
            urlView.setTypeface(Typeface.MONOSPACE);
            urlView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
            urlView.setGravity(Gravity.CENTER_HORIZONTAL);
            urlView.setTextIsSelectable(true);
            root.addView(urlView);

            TextView pinLabel = new TextView(getContext());
            pinLabel.setText("Pairing PIN");
            pinLabel.setTextColor(0xFF9DA9B0);
            pinLabel.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
            pinLabel.setGravity(Gravity.CENTER_HORIZONTAL);
            pinLabel.setPadding(0, dp(12), 0, dp(2));
            root.addView(pinLabel);

            pinView = new TextView(getContext());
            pinView.setTextColor(Color.WHITE);
            pinView.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
            pinView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 30);
            pinView.setGravity(Gravity.CENTER_HORIZONTAL);
            pinView.setPadding(0, 0, 0, dp(14));
            root.addView(pinView);

            LinearLayout row1 = new LinearLayout(getContext());
            row1.setOrientation(LinearLayout.HORIZONTAL);
            row1.setGravity(Gravity.CENTER_HORIZONTAL);
            Button copyBtn = makeBtn("Copy URL", new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    List<String> urls = urls();
                    if (!urls.isEmpty()) {
                        ClipboardManager clipboard = (ClipboardManager)
                                getContext().getSystemService(Context.CLIPBOARD_SERVICE);
                        clipboard.setPrimaryClip(ClipData.newPlainText("Wireless display", urls.get(0)));
                        Toast.makeText(getContext(), "Copied " + urls.get(0), Toast.LENGTH_SHORT).show();
                    }
                }
            });
            Button newPinBtn = makeBtn("New PIN", new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    nativeRegeneratePin();
                }
            });
            row1.addView(copyBtn);
            row1.addView(newPinBtn);
            root.addView(row1);

            LinearLayout row2 = new LinearLayout(getContext());
            row2.setOrientation(LinearLayout.HORIZONTAL);
            row2.setGravity(Gravity.CENTER_HORIZONTAL);
            row2.setPadding(0, dp(8), 0, 0);
            disconnectBtn = makeBtn("Disconnect", new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    nativeDisconnectClient();
                }
            });
            Button stopBtn = makeBtn("Stop", new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    nativeStop();
                }
            });
            Button closeBtn = makeBtn("Hide", new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    dismiss();
                }
            });
            row2.addView(disconnectBtn);
            row2.addView(stopBtn);
            row2.addView(closeBtn);
            root.addView(row2);

            ScrollView scroll = new ScrollView(getContext());
            scroll.addView(root);
            setContentView(scroll);
            if (getWindow() != null) {
                getWindow().setBackgroundDrawableResource(android.R.color.transparent);
                int screenW = getContext().getResources().getDisplayMetrics().widthPixels;
                int dialogW = Math.min(dp(340), Math.max(dp(260), screenW - dp(32)));
                getWindow().setLayout(dialogW, android.view.ViewGroup.LayoutParams.WRAP_CONTENT);
            }
            refresh();
        }

        @Override
        public void onWindowFocusChanged(boolean hasFocus) {
            super.onWindowFocusChanged(hasFocus);
            if (hasFocus) {
                // Android dropped the notification if the user only allowed it now.
                WirelessDisplayService.update(getContext());
            }
        }

        void refresh() {
            List<String> urls = urls();
            if (clientConnected) {
                statusView.setText("Streaming " + streamSize() + (audioActive ? " • Audio on" : " • Video only")
                        + "\nYou can switch to other Android apps while streaming.");
            } else if (urls.isEmpty()) {
                statusView.setText("Connect to Wi-Fi or turn on your phone's hotspot, then open the URL in any browser.");
            } else {
                statusView.setText("Scan the QR code or open the URL in a browser on your TV, laptop, or tablet.");
            }

            if (urls.isEmpty()) {
                urlView.setText("No Wi-Fi / hotspot IP detected");
                qrView.setVisibility(View.GONE);
            } else {
                urlView.setText(TextUtils.join("\n", urls));
                // After the #, so the browser doesn't send it with the request for the page.
                String link = urls.get(0) + "/#pin=" + pairingPin.replace(" ", "");
                qrView.setImageBitmap(renderQrBitmap(link, dp(200)));
                qrView.setVisibility(View.VISIBLE);
            }

            pinView.setText(pairingPin);
            disconnectBtn.setVisibility(clientConnected ? View.VISIBLE : View.GONE);
        }

        private Button makeBtn(String label, View.OnClickListener listener) {
            Button btn = new Button(getContext());
            btn.setText(label);
            btn.setTextColor(0xFFE8EDF0);
            btn.setBackgroundTintList(ColorStateList.valueOf(0xFF374046));
            btn.setAllCaps(false);
            btn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
            btn.setOnClickListener(listener);
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT);
            lp.leftMargin = dp(4);
            lp.rightMargin = dp(4);
            btn.setLayoutParams(lp);
            return btn;
        }

        private int dp(int value) {
            return Math.round(value * getContext().getResources().getDisplayMetrics().density);
        }
    }

    // ------------------------------------------------------------------------
    // Native JNI declarations
    // ------------------------------------------------------------------------

    private static native void nativeStart(int port, boolean audio);
    static native void nativeStop();
    private static native void nativeRegeneratePin();
    private static native void nativeDisconnectClient();
    private static native byte[] nativeGetQrMatrix(String url);
    private static native void nativeOnResolution(int width, int height);
    private static native void nativeOnEncodedVideo(byte[] data, long ptsUs, boolean keyframe);
}
