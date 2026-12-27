package io.github.localdesktop;

import android.accessibilityservice.AccessibilityService;
import android.view.KeyEvent;
import android.view.accessibility.AccessibilityEvent;

public class KeyboardAccessibilityService extends AccessibilityService {
    static {
        System.loadLibrary("localdesktop");
    }

    @Override
    protected boolean onKeyEvent(KeyEvent event) {
        return nativeOnKeyEvent(event.getDeviceId(), event.getAction(), event.getKeyCode(),
                event.getScanCode(), event.getEventTime())
            || super.onKeyEvent(event);
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {}

    @Override
    public void onInterrupt() {}

    private static native boolean nativeOnKeyEvent(
        int device, int action, int keyCode, int scanCode, long time);
}
