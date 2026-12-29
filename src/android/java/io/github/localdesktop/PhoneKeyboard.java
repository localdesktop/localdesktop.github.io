package io.github.localdesktop;

import android.app.Activity;
import android.content.Context;
import android.os.Build;
import android.text.Editable;
import android.text.Selection;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import java.util.List;

/**
 * The Android keyboard on the phone's own screen, typing into the desktop shown there.
 */
final class PhoneKeyboard {
    private static View input;
    /** What last took the text of the Android keyboard: `input`, or a button of the trackpad. */
    private static View typing;
    /** What the text field on the desktop is for: see {@link android.text.InputType}. */
    private static int inputType;

    private PhoneKeyboard() {}

    static void show(Activity activity) {
        final View input = attach(activity);
        input.setFocusableInTouchMode(true);
        input.requestFocus();
        // After the input method has connected to the newly focused view.
        input.post(new Runnable() {
            @Override
            public void run() {
                // It may still have the empty connection of `leave`.
                manager(input).restartInput(input);
                manager(input).showSoftInput(input, 0);
            }
        });
    }

    static void hide() {
        if (input == null) {
            return;
        }
        manager(input).hideSoftInputFromWindow(input.getWindowToken(), 0);
        leave();
    }

    private static void leave() {
        input.setFocusable(false);
        input.clearFocus();
        // Nothing else takes the text now, so Android would leave the keyboard connected, and it
        // comes back by itself with the next key.
        manager(input).restartInput(input);
    }

    /** Another text field takes what is typed from now on. */
    static void setInputType(int inputType) {
        PhoneKeyboard.inputType = inputType;
        if (typing != null) {
            manager(typing).restartInput(typing);
        }
    }

    private static InputMethodManager manager(View view) {
        return (InputMethodManager)
                view.getContext().getSystemService(Context.INPUT_METHOD_SERVICE);
    }

    private static View attach(Activity activity) {
        if (input != null && input.getContext() == activity) {
            return input;
        }
        input = new View(activity) {
            @Override
            public boolean onCheckIsTextEditor() {
                return true;
            }

            @Override
            public InputConnection onCreateInputConnection(EditorInfo outAttrs) {
                return isFocusable() ? connect(this, outAttrs) : null;
            }
        };
        activity.addContentView(input, new ViewGroup.LayoutParams(1, 1));
        // NativeActivity leaves the keyboard state unspecified, so with a text view focused Android
        // brings the keyboard back by itself whenever the app comes to the front.
        activity.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN
                | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        if (Build.VERSION.SDK_INT >= 30) {
            Follower follower = new Follower();
            input.setOnApplyWindowInsetsListener(follower);
            // Android doesn't tell the views in it about animations.
            activity.getWindow().getDecorView().setWindowInsetsAnimationCallback(follower);
        }
        return input;
    }

    /** Tells where the keyboard is. A class of its own, because Android 10 can't load it. */
    private static final class Follower extends WindowInsetsAnimation.Callback
            implements View.OnApplyWindowInsetsListener {
        private boolean isUp;
        private boolean slides;
        /** How much of the screen's bottom it covers, in pixels, and will once it came to rest. */
        private int covered;
        private int end;

        Follower() {
            super(DISPATCH_MODE_CONTINUE_ON_SUBTREE);
        }

        /** Before the keyboard slides, this comes with where it will be. */
        @Override
        public WindowInsets onApplyWindowInsets(View view, WindowInsets insets) {
            boolean visible = insets.isVisible(WindowInsets.Type.ime());
            end = insets.getInsets(WindowInsets.Type.ime()).bottom;
            // A floating keyboard covers nothing, but brings the navigation bar.
            if (end <= insets.getInsetsIgnoringVisibility(WindowInsets.Type.navigationBars()).bottom) {
                end = 0;
            }
            if (!slides) {
                covered = end;
            }
            nativeOnInset(covered, end);
            if (!visible && isUp) {
                // Put away with the back gesture.
                leave();
            }
            isUp = visible;
            return insets;
        }

        @Override
        public void onPrepare(WindowInsetsAnimation animation) {
            slides |= isKeyboard(animation);
        }

        @Override
        public WindowInsets onProgress(WindowInsets insets, List<WindowInsetsAnimation> all) {
            if (slides && covered + end > 0) {
                covered = insets.getInsets(WindowInsets.Type.ime()).bottom;
                nativeOnInset(covered, end);
            }
            return insets;
        }

        @Override
        public void onEnd(WindowInsetsAnimation animation) {
            if (isKeyboard(animation)) {
                slides = false;
                // It may have been stopped on its way.
                input.requestApplyInsets();
            }
        }

        private static boolean isKeyboard(WindowInsetsAnimation animation) {
            return (animation.getTypeMask() & WindowInsets.Type.ime()) != 0;
        }
    }

    /** What the Android keyboard types into the desktop with, while `view` has the focus. */
    static InputConnection connect(View view, EditorInfo outAttrs) {
        typing = view;
        outAttrs.inputType = inputType;
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN
                | EditorInfo.IME_FLAG_NO_EXTRACT_UI
                | EditorInfo.IME_ACTION_NONE;
        outAttrs.initialSelStart = 0;
        outAttrs.initialSelEnd = 0;
        return new Writer(view);
    }

    /**
     * Keyboards go back to change words they already wrote. This keeps what they wrote, and passes
     * on how it changed.
     */
    private static final class Writer extends BaseInputConnection {
        private static final int[][] MODIFIERS = {
            {KeyEvent.META_CTRL_ON, KeyEvent.KEYCODE_CTRL_LEFT},
            {KeyEvent.META_ALT_ON, KeyEvent.KEYCODE_ALT_LEFT},
            {KeyEvent.META_SHIFT_ON, KeyEvent.KEYCODE_SHIFT_LEFT},
        };

        private final View view;
        private int batches;
        /** What the desktop has. */
        private String text = "";
        private int cursor;

        Writer(View view) {
            super(view, true);
            this.view = view;
        }

        @Override
        public boolean beginBatchEdit() {
            batches++;
            return true;
        }

        /** After every change: the superclass makes each of them a batch. */
        @Override
        public boolean endBatchEdit() {
            if (batches > 0 && --batches == 0) {
                passOn();
            }
            return batches > 0;
        }

        @Override
        public boolean setSelection(int start, int end) {
            boolean result = super.setSelection(start, end);
            if (batches == 0) {
                passOn();
            }
            return result;
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            int length = getEditable().length();
            boolean result = super.deleteSurroundingText(before, after);
            if (before > 0 && getEditable().length() == length) {
                // Something that was there before.
                press(KeyEvent.KEYCODE_DEL);
            }
            return result;
        }

        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            boolean pressed = event.getAction() == KeyEvent.ACTION_DOWN;
            if (event.getKeyCode() == KeyEvent.KEYCODE_DEL && cursor > 0) {
                if (pressed) {
                    deleteSurroundingText(Character.charCount(text.codePointBefore(cursor)), 0);
                }
                return true;
            }
            if (KeyEvent.isModifierKey(event.getKeyCode())) {
                return TrackpadControls.forwardKey(event);
            }
            if (pressed) {
                forwardModifiers(event, KeyEvent.ACTION_DOWN);
            }
            boolean taken = TrackpadControls.forwardKey(event);
            if (pressed) {
                forwardModifiers(event, KeyEvent.ACTION_UP);
            }
            if (!taken) {
                return super.sendKeyEvent(event);
            }
            if (!pressed && !text.isEmpty()) {
                // The cursor may be anywhere now.
                manager(view).restartInput(view);
            }
            return true;
        }

        @Override
        public boolean performContextMenuAction(int id) {
            if (id == android.R.id.selectAll) {
                pressWithControl(KeyEvent.KEYCODE_A);
            } else if (id == android.R.id.cut) {
                pressWithControl(KeyEvent.KEYCODE_X);
            } else if (id == android.R.id.copy) {
                pressWithControl(KeyEvent.KEYCODE_C);
            } else if (id == android.R.id.paste) {
                pressWithControl(KeyEvent.KEYCODE_V);
            } else {
                return false;
            }
            return true;
        }

        private void passOn() {
            Editable content = getEditable();
            String now = content.toString();
            int end = Math.max(Selection.getSelectionEnd(content), 0);
            if (!now.equals(text)) {
                int same = 0;
                int most = Math.min(cursor, end);
                while (same < most && now.charAt(same) == text.charAt(same)) {
                    same++;
                }
                if (same > 0 && Character.isHighSurrogate(now.charAt(same - 1))) {
                    same--;
                }
                int rest = 0;
                most = Math.min(now.length(), text.length()) - same;
                while (rest < most
                        && now.charAt(now.length() - 1 - rest) == text.charAt(text.length() - 1 - rest)) {
                    rest++;
                }
                if (rest > 0 && Character.isLowSurrogate(now.charAt(now.length() - rest))) {
                    rest--;
                }
                moveCursor(text.length() - rest);
                nativeOnText(text.substring(same, cursor), now.substring(same, now.length() - rest));
                text = now;
                cursor = now.length() - rest;
            }
            moveCursor(end);
            manager(view).updateSelection(view, Selection.getSelectionStart(content), end,
                    getComposingSpanStart(content), getComposingSpanEnd(content));
        }

        private void moveCursor(int to) {
            for (; cursor < to; cursor = text.offsetByCodePoints(cursor, 1)) {
                press(KeyEvent.KEYCODE_DPAD_RIGHT);
            }
            for (; cursor > to; cursor = text.offsetByCodePoints(cursor, -1)) {
                press(KeyEvent.KEYCODE_DPAD_LEFT);
            }
        }

        /** Many keyboards don't press them, and only tell that they are on. */
        private static void forwardModifiers(KeyEvent event, int action) {
            for (int[] modifier : MODIFIERS) {
                if ((event.getMetaState() & modifier[0]) != 0) {
                    TrackpadControls.forwardKey(new KeyEvent(action, modifier[1]));
                }
            }
        }

        private static void press(int keyCode) {
            TrackpadControls.forwardKey(new KeyEvent(KeyEvent.ACTION_DOWN, keyCode));
            TrackpadControls.forwardKey(new KeyEvent(KeyEvent.ACTION_UP, keyCode));
        }

        private static void pressWithControl(int keyCode) {
            TrackpadControls.forwardKey(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_CTRL_LEFT));
            press(keyCode);
            TrackpadControls.forwardKey(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_CTRL_LEFT));
        }
    }

    /** `text` was typed in place of what was `removed` before the cursor. */
    private static native void nativeOnText(String removed, String text);

    /** See {@link Follower}. */
    static native void nativeOnInset(int covered, int end);
}
