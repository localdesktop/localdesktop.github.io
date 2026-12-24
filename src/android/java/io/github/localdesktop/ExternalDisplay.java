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

/** Shows the desktop on an external monitor while the phone becomes a trackpad. */
public final class ExternalDisplay {
    static {
        System.loadLibrary("localdesktop");
    }

    private static Activity activity;
    private static DisplayManager displayManager;
    private static DesktopPresentation presentation;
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
                if (presentation != null && controls == null) {
                    controls = new TrackpadControls(activity, isWireless(presentation.getDisplay()));
                    controls.show();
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
        Display display = null;
        for (Display it : displayManager.getDisplays(DisplayManager.DISPLAY_CATEGORY_PRESENTATION)) {
            // A monitor comes before the wireless display.
            if (display == null || isWireless(display)) {
                display = it;
            }
        }
        if (presentation != null && presentation.getDisplay().getDisplayId() == (display == null ? -1 : display.getDisplayId())) {
            return;
        }
        dismiss();
        if (display == null) {
            return;
        }
        presentation = new DesktopPresentation(activity, display);
        try {
            presentation.show();
        } catch (WindowManager.InvalidDisplayException e) {
            presentation = null;
            return;
        }
        PhoneKeyboard.hide();
        boolean wireless = isWireless(display);
        controls = new TrackpadControls(activity, wireless);
        controls.show();
        Toast.makeText(activity, "The desktop is on the " + (wireless ? "wireless" : "external")
                + " display. Use this screen as a trackpad.",
                Toast.LENGTH_LONG).show();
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
        if (presentation != null) {
            presentation.dismiss();
            presentation = null;
        }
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
            TrackpadControls.forwardKey(event);
            return true;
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
            nativeOnPointer(event.getX(), event.getY(), false, buttons, scrollX, scrollY);
            return true;
        }

        @Override
        public void surfaceCreated(SurfaceHolder holder) {}

        @Override
        public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
            DisplayMetrics metrics = getContext().getResources().getDisplayMetrics();
            nativeSurfaceChanged(holder.getSurface(), width, height, metrics.densityDpi,
                    getDisplay().getRefreshRate());
        }

        @Override
        public void surfaceDestroyed(SurfaceHolder holder) {
            nativeSurfaceDestroyed();
        }
    }

    private static native void nativeSurfaceChanged(
        Surface surface, int width, int height, int densityDpi, float refreshRate);

    private static native void nativeSurfaceDestroyed();

    static native void nativeOnPointer(
        float x, float y, boolean relative, int buttons, float scrollX, float scrollY);
}
