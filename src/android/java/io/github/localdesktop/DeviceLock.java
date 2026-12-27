package io.github.localdesktop;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.ActivityManager.RunningAppProcessInfo;
import android.app.Fragment;
import android.app.KeyguardManager;
import android.content.Intent;
import android.hardware.biometrics.BiometricManager.Authenticators;
import android.hardware.biometrics.BiometricPrompt;
import android.os.Build;
import android.os.CancellationSignal;

/** Android finds out whether the phone's owner is there: see {@code device_lock.rs}. */
public final class DeviceLock {
    static {
        System.loadLibrary("localdesktop");
    }

    interface Answer {
        void on(boolean yes);
    }

    private static CancellationSignal prompt = new CancellationSignal();

    private DeviceLock() {}

    static void ask(final Activity activity, final int number, final String title,
            final String text, final boolean without) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                ask(activity, title, text, without, new Answer() {
                    @Override
                    public void on(boolean yes) {
                        nativeOnAnswer(number, yes);
                    }
                });
            }
        });
    }

    /** {@code without} is the answer of a phone without a lock. */
    static void ask(Activity activity, String title, String text, boolean without, Answer answer) {
        prompt.cancel();
        KeyguardManager keyguard = activity.getSystemService(KeyguardManager.class);
        RunningAppProcessInfo us = new RunningAppProcessInfo();
        ActivityManager.getMyMemoryState(us);
        if (!keyguard.isDeviceSecure()) {
            answer.on(without);
        } else if (us.importance != RunningAppProcessInfo.IMPORTANCE_FOREGROUND) {
            // Nobody would know why another app asks.
            answer.on(false);
        } else if (Build.VERSION.SDK_INT >= 30) {
            show(activity, title, text, answer);
        } else {
            Before11 page = new Before11();
            page.answer = answer;
            activity.getFragmentManager().beginTransaction().add(page, null).commitAllowingStateLoss();
            activity.getFragmentManager().executePendingTransactions();
            page.startActivityForResult(keyguard.createConfirmDeviceCredentialIntent(title, text), 0);
        }
    }

    private static void show(Activity activity, String title, String text, final Answer answer) {
        prompt = new CancellationSignal();
        new BiometricPrompt.Builder(activity)
                .setTitle(title)
                .setDescription(text)
                .setAllowedAuthenticators(
                        Authenticators.BIOMETRIC_WEAK | Authenticators.DEVICE_CREDENTIAL)
                .build()
                .authenticate(prompt, activity.getMainExecutor(),
                        new BiometricPrompt.AuthenticationCallback() {
                            @Override
                            public void onAuthenticationSucceeded(
                                    BiometricPrompt.AuthenticationResult result) {
                                answer.on(true);
                            }

                            @Override
                            public void onAuthenticationError(int code, CharSequence text) {
                                answer.on(false);
                            }
                        });
    }

    /** Nobody waits for the answer anymore. */
    static void withdraw(Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                prompt.cancel();
            }
        });
    }

    /** That of the desktop is Android's own, but a fragment gets the answer in every activity. */
    public static final class Before11 extends Fragment {
        private Answer answer;

        @Override
        public void onActivityResult(int code, int result, Intent data) {
            if (answer != null) {
                answer.on(result == Activity.RESULT_OK);
            }
            getFragmentManager().beginTransaction().remove(this).commitAllowingStateLoss();
        }
    }

    private static native void nativeOnAnswer(int number, boolean yes);
}
