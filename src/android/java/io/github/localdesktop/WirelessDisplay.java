package io.github.localdesktop;

import android.app.Activity;
import android.app.Dialog;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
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
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.Enumeration;
import java.util.List;

/**
 * Coordinates Android-side Wireless Display components:
 * <ul>
 *   <li>Hardware H.264 {@link MediaCodec} surface encoder fed directly by the Smithay EGL compositor</li>
 *   <li>Pairing dialog with scannable QR code, LAN/hotspot URLs, and 6-digit PIN</li>
 *   <li>Foreground service updates ({@link WirelessDisplayService}) and mDNS registration ({@link NsdManager})</li>
 *   <li>Live settings sync from {@link SettingsActivity} (which runs in its own {@code :settings} process)</li>
 * </ul>
 */
public final class WirelessDisplay {
    private static final String TAG = "WirelessDisplay";
    static final String ACTION_SETTINGS_CHANGED = "io.github.localdesktop.WIRELESS_SETTINGS_CHANGED";

    static {
        System.loadLibrary("localdesktop");
    }

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final Object ENCODER_LOCK = new Object();

    private static volatile Activity activity;
    private static boolean receiverRegistered;

    // Last status snapshot published by Rust.
    private static volatile boolean running;
    private static volatile int serverPort = 8080;
    private static volatile String pairingPin = "";
    private static volatile String pairingQrToken = "";
    private static volatile boolean clientConnected;
    private static volatile int streamWidth;
    private static volatile int streamHeight;
    private static volatile boolean audioActive;

    // Hardware H.264 encoder state.
    private static MediaCodec videoCodec;
    private static Surface videoSurface;
    private static Thread videoDrainThread;
    private static volatile boolean encoderRunning;
    private static byte[] cachedSpsPps;

    // mDNS service registration.
    private static NsdManager nsdManager;
    private static NsdManager.RegistrationListener nsdListener;
    private static int nsdPort = -1;

    // Pairing dialog (when currently shown).
    private static PairingDialog pairingDialog;

    private static final BroadcastReceiver SETTINGS_RECEIVER = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (!ACTION_SETTINGS_CHANGED.equals(intent.getAction())) {
                return;
            }
            SharedPreferences prefs = context.getSharedPreferences(SettingsActivity.PREFERENCES, Context.MODE_PRIVATE);
            SharedPreferences defaults = context.getSharedPreferences(SettingsActivity.DEFAULTS, Context.MODE_PRIVATE);
            boolean enabled = prefs.getBoolean("wireless_display", defaults.getBoolean("wireless_display", false));
            boolean audio = prefs.getBoolean("wireless_audio", defaults.getBoolean("wireless_audio", true));
            int port = parsePort(prefs.getString("wireless_port", defaults.getString("wireless_port", "8080")));
            nativeSetEnabled(enabled, port, audio);
            if (enabled && activity != null) {
                showPairingDialog(activity);
            }
        }
    };

    private WirelessDisplay() {}

    public static void bindActivity(final Activity act) {
        activity = act;
        MAIN.post(new Runnable() {
            @Override
            public void run() {
                if (!receiverRegistered && act != null) {
                    IntentFilter filter = new IntentFilter(ACTION_SETTINGS_CHANGED);
                    try {
                        if (Build.VERSION.SDK_INT >= 33) {
                            act.getApplicationContext().registerReceiver(
                                    SETTINGS_RECEIVER, filter, Context.RECEIVER_NOT_EXPORTED);
                        } else {
                            act.getApplicationContext().registerReceiver(SETTINGS_RECEIVER, filter);
                        }
                        receiverRegistered = true;
                    } catch (Throwable t) {
                        Log.w(TAG, "Failed to register wireless settings receiver", t);
                    }
                }
            }
        });
    }

    static boolean isRunning() {
        try {
            return running || nativeIsRunning();
        } catch (Throwable t) {
            return running;
        }
    }

    static boolean hasActiveActivity() {
        return activity != null;
    }

    static String tileSubtitle() {
        if (!isRunning()) {
            return "Off";
        }
        if (clientConnected && streamWidth > 0 && streamHeight > 0) {
            return streamWidth + "×" + streamHeight;
        }
        return pairingPin.isEmpty() ? ("Port " + serverPort) : ("PIN " + pairingPin);
    }

    static void startFromTile(Context context) {
        SharedPreferences prefs = context.getSharedPreferences(SettingsActivity.PREFERENCES, Context.MODE_PRIVATE);
        SharedPreferences defaults = context.getSharedPreferences(SettingsActivity.DEFAULTS, Context.MODE_PRIVATE);
        boolean audio = prefs.getBoolean("wireless_audio", defaults.getBoolean("wireless_audio", true));
        int port = parsePort(prefs.getString("wireless_port", defaults.getString("wireless_port", "8080")));
        nativeSetEnabled(true, port, audio);
        Activity act = activity;
        if (act != null) {
            showPairingDialog(act);
        }
    }

    static void stopFromUi(Context context) {
        running = false;
        clientConnected = false;
        audioActive = false;
        nativeSetEnabled(false, serverPort, false);
        WirelessDisplayService.stopService(context);
        unregisterMdns();
        MAIN.post(new Runnable() {
            @Override
            public void run() {
                if (pairingDialog != null) {
                    try {
                        pairingDialog.dismiss();
                    } catch (Throwable ignored) {}
                    pairingDialog = null;
                }
            }
        });
    }

    static void bringToFrontAndShowPairing(Context context) {
        Intent launch = context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
        if (launch != null) {
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            try {
                context.startActivity(launch);
            } catch (Throwable ignored) {}
        }
        final Activity act = activity;
        if (act != null) {
            MAIN.postDelayed(new Runnable() {
                @Override
                public void run() {
                    showPairingDialog(act);
                }
            }, 150);
        }
    }

    public static void showPairingDialog(final Activity act) {
        if (act == null) {
            return;
        }
        MAIN.post(new Runnable() {
            @Override
            public void run() {
                if (act.isFinishing()) {
                    return;
                }
                if (pairingDialog != null && pairingDialog.isShowing()) {
                    pairingDialog.refresh();
                    return;
                }
                pairingDialog = new PairingDialog(act);
                try {
                    pairingDialog.show();
                } catch (Throwable t) {
                    Log.w(TAG, "Failed to show pairing dialog", t);
                    pairingDialog = null;
                }
            }
        });
    }

    public static void onStatusChanged(
            final Activity act,
            final boolean isRunningNow,
            final int port,
            final String pin,
            final String qrToken,
            final boolean connected,
            final int width,
            final int height,
            final boolean isAudioActive) {
        final boolean justConnected = !clientConnected && connected;
        running = isRunningNow;
        serverPort = port;
        pairingPin = pin != null ? pin : "";
        pairingQrToken = qrToken != null ? qrToken : "";
        clientConnected = connected;
        streamWidth = width;
        streamHeight = height;
        audioActive = isAudioActive;

        final Context ctx = act != null ? act.getApplicationContext() : null;
        MAIN.post(new Runnable() {
            @Override
            public void run() {
                // Read the latest volatile snapshot so a stale disconnect callback queued during
                // teardown can never re-start the foreground service after Stop was requested.
                boolean nowRunning = running;
                boolean nowConnected = clientConnected;
                int nowPort = serverPort;
                int nowWidth = streamWidth;
                int nowHeight = streamHeight;
                boolean nowAudio = audioActive;

                if (ctx != null) {
                    if (nowRunning) {
                        String primaryUrl = primaryBaseUrl();
                        WirelessDisplayService.update(
                                ctx, primaryUrl, pairingPin, nowConnected, nowWidth, nowHeight, nowAudio);
                        registerMdns(ctx, nowPort);
                    } else {
                        WirelessDisplayService.stopService(ctx);
                        unregisterMdns();
                    }
                }
                if (pairingDialog != null && pairingDialog.isShowing()) {
                    if (!nowRunning || justConnected) {
                        try {
                            pairingDialog.dismiss();
                        } catch (Throwable ignored) {}
                        pairingDialog = null;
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

    public static void startEncoder(
            final Activity act,
            final int requestedWidth,
            final int requestedHeight,
            final int densityDpi,
            final int requestedFps) {
        synchronized (ENCODER_LOCK) {
            stopEncoderLocked(act, false);

            int fps = Math.max(15, Math.min(60, requestedFps));
            String encoderName = findBestAvcEncoderName();
            MediaCodec codec = null;
            int width = align(requestedWidth, 16, 320, 3840);
            int height = align(requestedHeight, 8, 240, 2160);

            try {
                codec = encoderName != null
                        ? MediaCodec.createByCodecName(encoderName)
                        : MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);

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
                boolean isSoftware = isSoftwareCodec(codec.getCodecInfo());
                configureVideoCodec(codec, width, height, fps, bitrate, isSoftware);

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

                Log.i(TAG, "Started H.264 encoder (" + (encoderName != null ? encoderName : "default")
                        + ") " + width + "x" + height + "@" + fps + "fps " + (bitrate / 1000) + "kbps");

                nativeSurfaceChanged(inputSurface, width, height, densityDpi, (float) fps);
                ExternalDisplay.setWirelessActive(act, true);
            } catch (Throwable t) {
                Log.e(TAG, "Failed to start H.264 MediaCodec encoder", t);
                if (codec != null) {
                    try { codec.release(); } catch (Throwable ignored) {}
                }
                stopEncoderLocked(act, true);
            }
        }
    }

    public static void stopEncoder(final Activity act) {
        synchronized (ENCODER_LOCK) {
            stopEncoderLocked(act, true);
        }
    }

    private static void stopEncoderLocked(Activity act, boolean notifyTrackpadOff) {
        boolean hadSurface = videoSurface != null || videoCodec != null;
        if (hadSurface) {
            // Must detach EGL surface BEFORE stopping/releasing MediaCodec + Surface.
            nativeSurfaceDestroyed();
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
        if (notifyTrackpadOff && act != null) {
            ExternalDisplay.setWirelessActive(act, false);
        }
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
            MediaCodec codec, int width, int height, int fps, int bitrate, boolean isSoftware) {
        MediaFormat format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        format.setInteger(MediaFormat.KEY_BIT_RATE, bitrate);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2);
        // Re-emit static desktop frames every 100 ms so browsers stay responsive when idle.
        format.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L);
        if (Build.VERSION.SDK_INT >= 29) {
            format.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
            if (!isSoftware) {
                format.setInteger(MediaFormat.KEY_PREPEND_HEADER_TO_SYNC_FRAMES, 1);
            }
        }
        if (Build.VERSION.SDK_INT >= 30 && !isSoftware) {
            format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);
        }
        try {
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
        } catch (Throwable firstErr) {
            Log.w(TAG, "Retrying MediaCodec.configure without optional low-latency keys", firstErr);
            MediaFormat basic = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height);
            basic.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
            basic.setInteger(MediaFormat.KEY_BIT_RATE, bitrate);
            basic.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
            basic.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2);
            basic.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L);
            if (Build.VERSION.SDK_INT >= 29) {
                basic.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
            }
            codec.configure(basic, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
        }
    }

    private static boolean isSoftwareCodec(MediaCodecInfo info) {
        if (Build.VERSION.SDK_INT >= 29) {
            return info.isSoftwareOnly();
        }
        String name = info.getName();
        return name.startsWith("OMX.google.")
                || name.startsWith("c2.android.")
                || name.toLowerCase().contains(".sw.");
    }

    private static String findBestAvcEncoderName() {
        try {
            MediaCodecList list = new MediaCodecList(MediaCodecList.REGULAR_CODECS);
            String fallbackSoftware = null;
            for (MediaCodecInfo info : list.getCodecInfos()) {
                if (!info.isEncoder()) {
                    continue;
                }
                boolean supportsAvc = false;
                for (String type : info.getSupportedTypes()) {
                    if (MediaFormat.MIMETYPE_VIDEO_AVC.equalsIgnoreCase(type)) {
                        supportsAvc = true;
                        break;
                    }
                }
                if (!supportsAvc) {
                    continue;
                }
                String name = info.getName();
                boolean isSoftware = name.startsWith("OMX.google.")
                        || name.startsWith("c2.android.")
                        || name.toLowerCase().contains(".sw.");
                if (Build.VERSION.SDK_INT >= 29) {
                    isSoftware = info.isSoftwareOnly();
                }
                if (!isSoftware) {
                    return name;
                }
                if (fallbackSoftware == null) {
                    fallbackSoftware = name;
                }
            }
            return fallbackSoftware;
        } catch (Throwable t) {
            return null;
        }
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
                        if (isKey && cachedSpsPps != null && !startsWithSps(payload)) {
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

    private static boolean startsWithSps(byte[] data) {
        if (data.length >= 5 && data[0] == 0 && data[1] == 0 && data[2] == 0 && data[3] == 1) {
            return (data[4] & 0x1F) == 7;
        }
        if (data.length >= 4 && data[0] == 0 && data[1] == 0 && data[2] == 1) {
            return (data[3] & 0x1F) == 7;
        }
        return false;
    }

    // ------------------------------------------------------------------------
    // LAN / Hotspot IP discovery & mDNS
    // ------------------------------------------------------------------------

    private static List<String> discoverLocalIpv4s() {
        final List<String[]> entries = new ArrayList<String[]>();
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface iface = ifaces.nextElement();
                if (!iface.isUp() || iface.isLoopback() || iface.isVirtual()) {
                    continue;
                }
                String name = iface.getName() != null ? iface.getName().toLowerCase() : "";
                Enumeration<InetAddress> addrs = iface.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    InetAddress addr = addrs.nextElement();
                    if (!(addr instanceof Inet4Address) || addr.isLoopbackAddress() || addr.isLinkLocalAddress()) {
                        continue;
                    }
                    String ip = addr.getHostAddress();
                    if (ip != null && !ip.isEmpty()) {
                        entries.add(new String[] {name, ip});
                    }
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "Failed to enumerate network interfaces", t);
        }

        Collections.sort(entries, new Comparator<String[]>() {
            @Override
            public int compare(String[] a, String[] b) {
                return Integer.compare(ifacePriority(a[0]), ifacePriority(b[0]));
            }
        });

        List<String> result = new ArrayList<String>();
        for (String[] entry : entries) {
            if (!result.contains(entry[1])) {
                result.add(entry[1]);
            }
        }
        return result;
    }

    private static int ifacePriority(String name) {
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

    public static String getLocalIpv4Csv() {
        List<String> ips = discoverLocalIpv4s();
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < ips.size(); i++) {
            if (i > 0) sb.append(',');
            sb.append(ips.get(i));
        }
        return sb.toString();
    }

    private static String primaryBaseUrl() {
        List<String> ips = discoverLocalIpv4s();
        if (ips.isEmpty()) {
            return "";
        }
        return "http://" + ips.get(0) + ":" + serverPort;
    }

    private static void registerMdns(Context context, int port) {
        if (port <= 0 || (nsdListener != null && nsdPort == port)) {
            return;
        }
        unregisterMdns();
        try {
            nsdManager = (NsdManager) context.getSystemService(Context.NSD_SERVICE);
            if (nsdManager == null) {
                return;
            }
            NsdServiceInfo info = new NsdServiceInfo();
            info.setServiceName("Local Desktop");
            info.setServiceType("_http._tcp.");
            info.setPort(port);
            nsdListener = new NsdManager.RegistrationListener() {
                @Override
                public void onServiceRegistered(NsdServiceInfo nsdServiceInfo) {
                    Log.i(TAG, "mDNS registered: " + nsdServiceInfo.getServiceName());
                }
                @Override
                public void onRegistrationFailed(NsdServiceInfo serviceInfo, int errorCode) {
                    Log.d(TAG, "mDNS registration failed: " + errorCode);
                }
                @Override
                public void onServiceUnregistered(NsdServiceInfo arg0) {}
                @Override
                public void onUnregistrationFailed(NsdServiceInfo serviceInfo, int errorCode) {}
            };
            nsdPort = port;
            nsdManager.registerService(info, NsdManager.PROTOCOL_DNS_SD, nsdListener);
        } catch (Throwable t) {
            Log.d(TAG, "Unable to register mDNS service", t);
        }
    }

    private static void unregisterMdns() {
        if (nsdManager != null && nsdListener != null) {
            try {
                nsdManager.unregisterService(nsdListener);
            } catch (Throwable ignored) {}
        }
        nsdListener = null;
        nsdPort = -1;
    }

    private static int parsePort(String raw) {
        if (raw == null) return 8080;
        try {
            int p = Integer.parseInt(raw.trim());
            return (p >= 1024 && p <= 65535) ? p : 8080;
        } catch (NumberFormatException e) {
            return 8080;
        }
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
            bg.setColor(0xFF151922);
            bg.setCornerRadius(dp(16));
            bg.setStroke(dp(1), 0xFF2B3445);
            root.setBackground(bg);

            TextView title = new TextView(getContext());
            title.setText("Wireless Display");
            title.setTextColor(0xFFEEF2F8);
            title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
            title.setTypeface(Typeface.DEFAULT_BOLD);
            root.addView(title);

            statusView = new TextView(getContext());
            statusView.setTextColor(0xFF9AA6BC);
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
            urlView.setTextColor(0xFF8AB4FF);
            urlView.setTypeface(Typeface.MONOSPACE);
            urlView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
            urlView.setGravity(Gravity.CENTER_HORIZONTAL);
            urlView.setTextIsSelectable(true);
            root.addView(urlView);

            TextView pinLabel = new TextView(getContext());
            pinLabel.setText("Pairing PIN");
            pinLabel.setTextColor(0xFF9AA6BC);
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
                    String base = primaryBaseUrl();
                    if (!base.isEmpty()) {
                        ClipboardManager cm = (ClipboardManager)
                                getContext().getSystemService(Context.CLIPBOARD_SERVICE);
                        if (cm != null) {
                            cm.setPrimaryClip(ClipData.newPlainText("Wireless Display URL", base));
                            Toast.makeText(getContext(), "Copied " + base, Toast.LENGTH_SHORT).show();
                        }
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
                    stopFromUi(getContext());
                    dismiss();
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

        void refresh() {
            List<String> ips = discoverLocalIpv4s();
            if (clientConnected) {
                String res = (streamWidth > 0 && streamHeight > 0)
                        ? (streamWidth + "×" + streamHeight) : "Connected";
                statusView.setText("Streaming " + res + (audioActive ? " • Audio on" : " • Video only")
                        + "\nYou can switch to other Android apps while streaming.");
            } else if (ips.isEmpty()) {
                statusView.setText("Connect to Wi-Fi or turn on your phone's hotspot, then open the URL in any browser.");
            } else {
                statusView.setText("Scan the QR code or open the URL in a browser on your TV, laptop, or tablet.");
            }

            if (ips.isEmpty()) {
                urlView.setText("No Wi-Fi / hotspot IP detected");
                qrView.setVisibility(View.GONE);
            } else {
                StringBuilder urls = new StringBuilder();
                for (int i = 0; i < ips.size(); i++) {
                    if (i > 0) urls.append('\n');
                    urls.append("http://").append(ips.get(i)).append(':').append(serverPort);
                }
                urlView.setText(urls.toString());

                String qrUrl = "http://" + ips.get(0) + ":" + serverPort + "/?token=" + pairingQrToken;
                Bitmap bmp = renderQrBitmap(qrUrl, dp(200));
                if (bmp != null) {
                    qrView.setImageBitmap(bmp);
                    qrView.setVisibility(View.VISIBLE);
                } else {
                    qrView.setVisibility(View.GONE);
                }
            }

            pinView.setText(pairingPin.isEmpty() ? "------" : pairingPin);
            disconnectBtn.setVisibility(clientConnected ? View.VISIBLE : View.GONE);
        }

        private Button makeBtn(String label, View.OnClickListener listener) {
            Button btn = new Button(getContext());
            btn.setText(label);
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

    private static native void nativeSetEnabled(boolean enabled, int port, boolean audio);
    private static native boolean nativeToggle();
    private static native boolean nativeIsRunning();
    private static native void nativeRegeneratePin();
    private static native void nativeDisconnectClient();
    private static native byte[] nativeGetQrMatrix(String url);
    private static native void nativeSurfaceChanged(
            Surface surface, int width, int height, int densityDpi, float refreshRate);
    private static native void nativeSurfaceDestroyed();
    private static native void nativeOnEncodedVideo(byte[] data, long ptsUs, boolean keyframe);
}
