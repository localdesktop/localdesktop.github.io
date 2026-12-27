package io.github.localdesktop;

import android.app.Activity;
import android.hardware.input.InputManager;
import android.os.Handler;
import android.os.Looper;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;

import java.util.Arrays;

/** The game controllers that are connected, for `controllers.rs`. */
final class Controllers implements InputManager.InputDeviceListener {
    private Controllers() {}

    static void watch(Activity activity) {
        System.loadLibrary("localdesktop");
        Controllers watcher = new Controllers();
        activity.getSystemService(InputManager.class)
                .registerInputDeviceListener(watcher, new Handler(Looper.getMainLooper()));
        watcher.onInputDeviceAdded(0);
    }

    @Override
    public void onInputDeviceAdded(int deviceId) {
        int[] ids = InputDevice.getDeviceIds();
        int count = 0;
        for (int id : ids) {
            InputDevice device = InputDevice.getDevice(id);
            // Some fingerprint readers have the button, and some keyboards a kind of stick.
            if (device != null && device.supportsSource(InputDevice.SOURCE_JOYSTICK)
                    && device.hasKeys(KeyEvent.KEYCODE_BUTTON_A)[0]) {
                ids[count++] = id;
            }
        }
        nativeOnChanged(Arrays.copyOf(ids, count));
    }

    @Override
    public void onInputDeviceRemoved(int deviceId) {
        onInputDeviceAdded(deviceId);
    }

    @Override
    public void onInputDeviceChanged(int deviceId) {
        onInputDeviceAdded(deviceId);
    }

    /** Whether it was a stick or trigger, in a window that isn't the desktop's. */
    static boolean take(MotionEvent event) {
        if (!event.isFromSource(InputDevice.SOURCE_JOYSTICK)) {
            return false;
        }
        float[] axes = new float[24];
        for (int axis = 0; axis < axes.length; axis++) {
            axes[axis] = event.getAxisValue(axis);
        }
        nativeOnMotion(event.getDeviceId(), axes);
        return true;
    }

    private static native void nativeOnChanged(int[] devices);

    private static native void nativeOnMotion(int device, float[] axes);
}
