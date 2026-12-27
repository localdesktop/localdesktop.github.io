package io.github.localdesktop;

import android.app.Activity;
import android.app.Presentation;
import android.content.Context;
import android.content.pm.ActivityInfo;
import android.hardware.display.DisplayManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.DisplayMetrics;
import android.view.Display;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.PointerIcon;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowManager;
import android.widget.Toast;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.Map;

/** Shows the desktop on all external displays while the phone becomes a trackpad. */
public final class ExternalDisplay {
    static {
        System.loadLibrary("localdesktop");
    }

    private static Activity activity;
    private static DisplayManager displayManager;
    /** By the ids of their displays. */
    private static final Map<Integer, DesktopPresentation> presentations = new HashMap<>();
    private static TrackpadControls controls;

    private static final DisplayManager.DisplayListener LISTENER = new DisplayManager.DisplayListener() {
        @Override
        public void onDisplayAdded(int displayId) {
            update();
        }

        @Override
        public void onDisplayRemoved(int displayId) {
            update();
        }

        @Override
        public void onDisplayChanged(int displayId) {}
    };

    private ExternalDisplay() {}

    public static void start(final Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (ExternalDisplay.activity == null) {
                    ExternalDisplay.activity = activity;
                    displayManager = (DisplayManager) activity.getSystemService(Context.DISPLAY_SERVICE);
                    displayManager.registerDisplayListener(LISTENER, new Handler(Looper.getMainLooper()));
                }
                update();
                if (!presentations.isEmpty() && controls == null) {
                    showControls();
                }
            }
        });
    }

    /** The app went to the background: keep the desktop on the monitor, put the phone's controls away. */
    public static void background(Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (controls != null) {
                    controls.dismiss();
                    controls = null;
                }
            }
        });
    }

    /**
     * Type into the desktop with the Android keyboard, over the trackpad or on the phone's own
     * screen.
     */
    public static void showKeyboard(final Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (controls != null) {
                    controls.setKeyboardShown(true);
                } else {
                    PhoneKeyboard.show(activity);
                }
            }
        });
    }

    public static void hideKeyboard(Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (controls != null) {
                    controls.setKeyboardShown(false);
                } else {
                    PhoneKeyboard.hide();
                }
            }
        });
    }

    /** The Android keyboard now types into a text field for this: see {@link android.text.InputType}. */
    public static void setInputType(Activity activity, final int inputType) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                PhoneKeyboard.setInputType(inputType);
            }
        });
    }

    public static void stop(Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (displayManager != null) {
                    displayManager.unregisterDisplayListener(LISTENER);
                }
                dismiss();
                ExternalDisplay.activity = null;
            }
        });
    }

    private static void update() {
        if (activity == null) {
            return;
        }
        boolean wasEmpty = presentations.isEmpty();
        boolean wasWireless = isWireless();
        Map<Integer, Display> displays = new HashMap<>();
        for (Display it : displayManager.getDisplays(DisplayManager.DISPLAY_CATEGORY_PRESENTATION)) {
            // That of scrcpy shows an app that somebody tests, such as another Local Desktop.
            if (it.isValid() && !"scrcpy".equals(it.getName())) {
                displays.put(it.getDisplayId(), it);
            }
        }
        for (Integer id : new ArrayList<>(presentations.keySet())) {
            if (!displays.containsKey(id)) {
                presentations.remove(id).dismiss();
            }
        }
        for (Integer id : displays.keySet()) {
            if (presentations.containsKey(id)) {
                continue;
            }
            DesktopPresentation added = new DesktopPresentation(activity, displays.get(id));
            try {
                added.show();
                presentations.put(id, added);
            } catch (WindowManager.InvalidDisplayException e) {
                // It is gone already.
            }
        }
        if (presentations.isEmpty()) {
            dismiss();
        } else if (wasEmpty) {
            PhoneKeyboard.hide();
            showControls();
            Toast.makeText(activity, "The desktop is on the " + (isWireless() ? "wireless" : "external")
                    + " display. Use this screen as a trackpad.",
                    Toast.LENGTH_LONG).show();
        } else if (controls != null && isWireless() != wasWireless) {
            controls.dismiss();
            showControls();
        }
    }

    /** With a mouse, the controls take it from the activity. */
    static boolean hasFocus(Activity activity) {
        return activity.hasWindowFocus()
                || controls != null && controls.getWindow().getDecorView().hasWindowFocus();
    }

    private static void showControls() {
        controls = new TrackpadControls(activity, isWireless());
        controls.show();
    }

    private static void dismiss() {
        if (controls != null) {
            controls.dismiss();
            controls = null;
        }
        if (activity != null) {
            // The rotate button may have turned the screen; follow the phone again.
            activity.setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED);
        }
        for (DesktopPresentation it : presentations.values()) {
            it.dismiss();
        }
        presentations.clear();
    }

    private static boolean isWireless() {
        for (DesktopPresentation it : presentations.values()) {
            if (isWireless(it.getDisplay())) {
                return true;
            }
        }
        return false;
    }

    /** The virtual display that {@link WirelessDisplay} encodes. */
    private static boolean isWireless(Display display) {
        return (display.getFlags() & Display.FLAG_PRIVATE) != 0;
    }

    private static final class DesktopPresentation extends Presentation implements SurfaceHolder.Callback {
        DesktopPresentation(Context context, Display display) {
            super(context, display);
        }

        @Override
        protected void onCreate(Bundle savedInstanceState) {
            super.onCreate(savedInstanceState);
            setCancelable(false);
            KeyboardShortcutsPrompt.capture(getWindow());
            if (!isWireless(getDisplay())) {
                getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
            SurfaceView view = new SurfaceView(getContext());
            view.getHolder().addCallback(this);
            // The desktop draws its own cursor where a mouse on this display points.
            view.setPointerIcon(PointerIcon.getSystemIcon(getContext(), PointerIcon.TYPE_NULL));
            view.setOnGenericMotionListener(new View.OnGenericMotionListener() {
                @Override
                public boolean onGenericMotion(View view, MotionEvent event) {
                    return onPointer(event, false);
                }
            });
            view.setOnTouchListener(new View.OnTouchListener() {
                @Override
                public boolean onTouch(View view, MotionEvent event) {
                    return onPointer(event, true);
                }
            });
            setContentView(view);
        }

        @Override
        public void onWindowFocusChanged(boolean hasFocus) {
            super.onWindowFocusChanged(hasFocus);
            if (hasFocus) {
                ClipboardProvider.look(activity);
            }
        }

        @Override
        public boolean dispatchKeyEvent(KeyEvent event) {
            // A keyboard typing while the desktop on this display has focus.
            return TrackpadControls.forwardKey(event) || super.dispatchKeyEvent(event);
        }

        @Override
        public boolean dispatchGenericMotionEvent(MotionEvent event) {
            return Controllers.take(event) || super.dispatchGenericMotionEvent(event);
        }

        /** `pressing`: a touch event, which Android only sends while something is pressed. */
        private boolean onPointer(MotionEvent event, boolean pressing) {
            int buttons = event.getButtonState();
            // A touch screen or pen on the monitor clicks like a mouse, and so does a mouse that
            // reports no button (a touchpad tapping, an injected click).
            if (!event.isFromSource(InputDevice.SOURCE_MOUSE) || (pressing && buttons == 0)) {
                int action = event.getActionMasked();
                buttons = action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL
                        ? 0 : MotionEvent.BUTTON_PRIMARY;
            }
            float scrollX = 0;
            float scrollY = 0;
            if (event.getActionMasked() == MotionEvent.ACTION_SCROLL) {
                scrollX = event.getAxisValue(MotionEvent.AXIS_HSCROLL);
                scrollY = event.getAxisValue(MotionEvent.AXIS_VSCROLL);
            }
            nativeOnPointer(getDisplay().getDisplayId(), event.getX(), event.getY(), buttons, scrollX, scrollY);
            return true;
        }

        @Override
        public void surfaceCreated(SurfaceHolder holder) {}

        @Override
        public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
            DisplayMetrics metrics = getContext().getResources().getDisplayMetrics();
            Display display = getDisplay();
            nativeSurfaceChanged(display.getDisplayId(), display.getName(), isWireless(display),
                    holder.getSurface(), width, height, metrics.densityDpi, display.getRefreshRate());
        }

        @Override
        public void surfaceDestroyed(SurfaceHolder holder) {
            nativeSurfaceDestroyed(getDisplay().getDisplayId());
        }
    }

    private static native void nativeSurfaceChanged(
        int display, String name, boolean wireless, Surface surface, int width, int height,
        int densityDpi, float refreshRate);

    private static native void nativeSurfaceDestroyed(int display);

    /** On the phone x and y are how far the mouse moved, and the display is INVALID_DISPLAY. */
    static native void nativeOnPointer(
        int display, float x, float y, int buttons, float scrollX, float scrollY);
}
