package io.github.localdesktop;

import android.app.Activity;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.media.Image;
import android.media.ImageReader;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.util.Size;

import java.nio.ByteBuffer;
import java.util.Collections;

/** One of the phone's cameras while the guest films, for {@code camera.rs}. */
public final class Camera extends CameraDevice.StateCallback
        implements ImageReader.OnImageAvailableListener {
    static {
        System.loadLibrary("localdesktop");
    }

    private static final String TAG = "Camera";
    /** Phones film larger pictures than this with effort. */
    private static final int MOST_PIXELS = 1920 * 1440;
    /** The front and the back one. Everything here happens on the thread of {@code HANDLER}. */
    private static final Camera[] CAMERAS = new Camera[2];
    private static final boolean[] ASKED = new boolean[2];
    private static final Handler HANDLER;

    static {
        HandlerThread thread = new HandlerThread("camera");
        thread.start();
        HANDLER = new Handler(thread.getLooper());
    }

    private final Activity activity;
    private final int which;
    private final int sensor;
    private final ImageReader reader;
    private CameraDevice device;

    public static boolean exists(Activity activity, int which) {
        try {
            return find(activity.getSystemService(CameraManager.class), which) != null;
        } catch (CameraAccessException | RuntimeException e) {
            Log.w(TAG, "No camera", e);
            return false;
        }
    }

    /** Called all the time while the guest films, as Android may stop us or let us at any time. */
    public static void film(
            final Activity activity, final int which, final int width, final int height) {
        HANDLER.post(new Runnable() {
            @Override
            public void run() {
                if (CAMERAS[which] != null) {
                    return;
                }
                if (Bridges.state(activity, "Camera") != 1) {
                    if (!ASKED[which]) {
                        ASKED[which] = Bridges.need(activity, "Camera");
                    }
                    return;
                }
                try {
                    CAMERAS[which] = new Camera(activity, which, width, height);
                } catch (CameraAccessException | RuntimeException e) {
                    Log.w(TAG, "The camera didn't open: " + e.getMessage());
                }
            }
        });
    }

    public static void stop(Activity activity, final int which) {
        HANDLER.post(new Runnable() {
            @Override
            public void run() {
                ASKED[which] = false;
                if (CAMERAS[which] != null) {
                    CAMERAS[which].close();
                }
            }
        });
    }

    private static String find(CameraManager manager, int which) throws CameraAccessException {
        int facing = which == 0
                ? CameraCharacteristics.LENS_FACING_FRONT
                : CameraCharacteristics.LENS_FACING_BACK;
        for (String id : manager.getCameraIdList()) {
            Integer it = manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING);
            if (it != null && it == facing) {
                return id;
            }
        }
        return null;
    }

    private Camera(Activity activity, int which, int width, int height)
            throws CameraAccessException {
        this.activity = activity;
        this.which = which;
        CameraManager manager = activity.getSystemService(CameraManager.class);
        String id = find(manager, which);
        CameraCharacteristics about = manager.getCameraCharacteristics(id);
        sensor = about.get(CameraCharacteristics.SENSOR_ORIENTATION);
        Size[] sizes = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
                .getOutputSizes(ImageFormat.YUV_420_888);
        Size size = turn() % 180 == 0 ? choose(sizes, width, height) : choose(sizes, height, width);
        reader = ImageReader.newInstance(
                size.getWidth(), size.getHeight(), ImageFormat.YUV_420_888, 2);
        reader.setOnImageAvailableListener(this, HANDLER);
        manager.openCamera(id, this, HANDLER);
    }

    /** The smallest that fills the guest's picture, else the largest. */
    private static Size choose(Size[] sizes, int width, int height) {
        Size best = null;
        int bestPixels = 0;
        boolean bestFills = false;
        for (Size size : sizes) {
            int pixels = size.getWidth() * size.getHeight();
            boolean fills = size.getWidth() >= width && size.getHeight() >= height;
            if (pixels > MOST_PIXELS) {
                continue;
            }
            if (best == null || (fills != bestFills ? fills : fills == pixels < bestPixels)) {
                best = size;
                bestPixels = pixels;
                bestFills = fills;
            }
        }
        return best;
    }

    /** How far to turn a picture to the right until it is upright. */
    private int turn() {
        int display = activity.getWindowManager().getDefaultDisplay().getRotation() * 90;
        return (which == 0 ? sensor + display : sensor - display + 360) % 360;
    }

    private void close() {
        if (CAMERAS[which] == this) {
            CAMERAS[which] = null;
        }
        if (device != null) {
            device.close();
        }
        reader.close();
    }

    @Override
    public void onOpened(CameraDevice camera) {
        device = camera;
        if (CAMERAS[which] != this) {
            camera.close();
            return;
        }
        try {
            final CaptureRequest.Builder request =
                    camera.createCaptureRequest(CameraDevice.TEMPLATE_RECORD);
            request.addTarget(reader.getSurface());
            camera.createCaptureSession(
                    Collections.singletonList(reader.getSurface()),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            try {
                                session.setRepeatingRequest(request.build(), null, HANDLER);
                            } catch (CameraAccessException | IllegalStateException e) {
                                close();
                            }
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            close();
                        }
                    },
                    HANDLER);
        } catch (CameraAccessException | IllegalStateException e) {
            close();
        }
    }

    @Override
    public void onDisconnected(CameraDevice camera) {
        device = camera;
        close();
    }

    @Override
    public void onError(CameraDevice camera, int error) {
        Log.w(TAG, "The camera failed: " + error);
        device = camera;
        close();
    }

    @Override
    public void onImageAvailable(ImageReader reader) {
        try (Image image = CAMERAS[which] == this ? reader.acquireLatestImage() : null) {
            if (image == null) {
                return;
            }
            Image.Plane[] planes = image.getPlanes();
            nativeOnPicture(which, image.getWidth(), image.getHeight(), turn(),
                    planes[0].getBuffer(), planes[0].getRowStride(),
                    planes[1].getBuffer(), planes[2].getBuffer(),
                    planes[1].getRowStride(), planes[1].getPixelStride());
        }
    }

    private static native void nativeOnPicture(int which, int width, int height, int turn,
            ByteBuffer y, int yRow, ByteBuffer u, ByteBuffer v,
            int uvRow, int uvPixel);
}
