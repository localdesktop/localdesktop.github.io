package io.github.localdesktop;

import android.app.Activity;
import android.app.ActivityManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Typeface;
import android.os.Build;
import android.os.Bundle;
import android.os.Process;
import android.text.InputType;
import android.util.TypedValue;
import android.view.View;
import android.view.WindowInsets;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;
import android.widget.Toast;

/**
 * Local Desktop's settings, opened from the app's page in Android's settings. It runs in its own
 * process, so a desktop that is stuck can still be restarted from here.
 *
 * The app reads these when it starts and when they change (see `WirelessDisplay`).
 */
public final class SettingsActivity extends Activity {
    static {
        System.loadLibrary("localdesktop");
    }

    /**
     * This page and the desktop are two processes, and each would keep the values it read first:
     * MODE_MULTI_PROCESS reads the file again when the other one changed it.
     */
    static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("settings", MODE_MULTI_PROCESS);
    }

    private RadioGroup desktops;
    private EditText name;
    private EditText password;
    private Button change;
    private Button restart;
    private Switch display;
    private Switch audio;
    private EditText port;
    private Switch files;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (getActionBar() != null) {
            // Android 15 lays the page out under it; the title goes in the page instead.
            getActionBar().hide();
        }
        LinearLayout list = new LinearLayout(this);
        list.setOrientation(LinearLayout.VERTICAL);
        list.setPadding(dp(16), dp(8), dp(16), dp(24));
        add(list, new TextView(this), "Local Desktop settings", 28, 24);

        desktops = new RadioGroup(this);
        String names = nativeDesktops(getFilesDir().getPath(), getApplicationInfo().nativeLibraryDir);
        if (!names.isEmpty()) {
            addHeading(list, "Desktop");
            for (String name : names.split("\n")) {
                RadioButton desktop = add(desktops, new RadioButton(this), name, 16, 0);
                desktop.setId(desktops.getChildCount());
                desktop.setMinHeight(dp(44));
            }
            list.addView(desktops);
            addAccount(list);
        }

        addHeading(list, "Android");
        files = add(list, new Switch(this), "Use Android's files in Linux", 16, 12);
        files.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View view) {
                Bridges.open(SettingsActivity.this, Bridges.FILES);
            }
        });

        addHeading(list, "Wireless display");
        display = add(list, new Switch(this), "Show the desktop in web browsers nearby", 16, 12);
        audio = add(list, new Switch(this), "Send the sound too", 16, 12);
        port = addField(list, "Port", InputType.TYPE_CLASS_NUMBER);
        port.setHint("8080");

        Button restore = new Button(this);
        restore.setText("Restore defaults");
        restore.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View view) {
                preferences(SettingsActivity.this).edit().clear().commit();
                load();
                notifyWirelessChanged();
            }
        });
        restart = new Button(this);
        restart.setText("Restart Local Desktop");
        restart.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View view) {
                save();
                if (name == null || name.getError() == null) {
                    restartDesktop();
                }
            }
        });
        LinearLayout buttons = new LinearLayout(this);
        buttons.setPadding(0, dp(16), 0, 0);
        buttons.addView(restore);
        buttons.addView(restart);
        list.addView(buttons);

        // Opens at the top, without a field taking focus and bringing up the keyboard.
        list.setFocusableInTouchMode(true);
        list.requestFocus();
        final ScrollView scroll = new ScrollView(this);
        scroll.addView(list);
        if (Build.VERSION.SDK_INT >= 30) {
            // Clear of the status and navigation bars, which Android 15 draws over the page.
            scroll.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
                @Override
                public WindowInsets onApplyWindowInsets(View view, WindowInsets insets) {
                    android.graphics.Insets bars = insets.getInsets(
                            WindowInsets.Type.systemBars() | WindowInsets.Type.ime());
                    view.setPadding(bars.left, bars.top, bars.right, bars.bottom);
                    return insets;
                }
            });
        }
        setContentView(scroll);
    }

    @Override
    protected void onResume() {
        super.onResume();
        // The desktop's own settings may have changed since, and leaving saves what is here.
        load();
    }

    private void addAccount(LinearLayout list) {
        addHeading(list, "Account");
        name = addField(list, "Name",
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        password = addField(list, "New password",
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        change = new Button(this);
        change.setText("Change password");
        change.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View view) {
                final String text = password.getText().toString();
                password.setError(nativeCheckPassword(text));
                if (password.getError() != null) {
                    return;
                }
                DeviceLock.ask(SettingsActivity.this, "Change password", "", true,
                        new DeviceLock.Answer() {
                            @Override
                            public void on(boolean yes) {
                                if (yes) {
                                    changePassword(text);
                                }
                            }
                        });
            }
        });
        list.addView(change, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT));
    }

    private void changePassword(final String text) {
        change.setEnabled(false);
        // The next start may write the same files.
        restart.setEnabled(false);
        new Thread(new Runnable() {
            @Override
            public void run() {
                final String problem = nativeChangePassword(text);
                runOnUiThread(new Runnable() {
                    @Override
                    public void run() {
                        change.setEnabled(true);
                        restart.setEnabled(true);
                        password.setError(problem);
                        if (problem == null) {
                            password.setText("");
                            Toast.makeText(SettingsActivity.this, "Password changed",
                                    Toast.LENGTH_SHORT).show();
                        }
                    }
                });
            }
        }).start();
    }

    /** Android's own page has the real switch. */
    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        files.setChecked(Bridges.state(this, "Files") == 1);
    }

    @Override
    protected void onPause() {
        super.onPause();
        save();
        if (name != null && name.getError() != null) {
            Toast.makeText(this, name.getError(), Toast.LENGTH_SHORT).show();
        }
    }

    private void load() {
        if (desktops.getChildCount() > 0) {
            desktops.check(nativeChosenDesktop() + 1);
            name.setText(nativeName());
        }
        SharedPreferences preferences = preferences(this);
        display.setChecked(preferences.getBoolean("wireless_display", false));
        audio.setChecked(preferences.getBoolean("wireless_audio", true));
        port.setText(preferences.getString("wireless_port", ""));
    }

    private void save() {
        // Written before the desktop restarts and reads them.
        if (desktops.getChildCount() > 0) {
            nativeChooseDesktop(desktops.getCheckedRadioButtonId() - 1);
            name.setError(nativeChooseName(name.getText().toString()));
        }
        preferences(this).edit()
                .putBoolean("wireless_display", display.isChecked())
                .putBoolean("wireless_audio", audio.isChecked())
                .putString("wireless_port", port.getText().toString())
                .commit();
        notifyWirelessChanged();
    }

    private void notifyWirelessChanged() {
        Intent intent = new Intent(WirelessDisplay.ACTION_SETTINGS_CHANGED);
        intent.setPackage(getPackageName());
        sendBroadcast(intent);
    }

    /** Ends the desktop's process, which takes its Linux processes with it, and starts it again. */
    private void restartDesktop() {
        ActivityManager manager = (ActivityManager) getSystemService(Context.ACTIVITY_SERVICE);
        if (manager.getRunningAppProcesses() != null) {
            for (ActivityManager.RunningAppProcessInfo info : manager.getRunningAppProcesses()) {
                if (info.processName.equals(getPackageName())) {
                    Process.killProcess(info.pid);
                }
            }
        }
        Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (launch == null) {
            Toast.makeText(this, "Open Local Desktop to apply the changes.", Toast.LENGTH_LONG).show();
            return;
        }
        launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        startActivity(launch);
        finish();
    }

    private void addHeading(LinearLayout list, String text) {
        TextView heading = add(list, new TextView(this), text, 14, 24);
        heading.setTypeface(Typeface.DEFAULT_BOLD);
        heading.setTextColor(accentColor());
    }

    private <T extends TextView> T add(LinearLayout list, T view, String text, int size, int top) {
        view.setText(text);
        view.setTextSize(TypedValue.COMPLEX_UNIT_SP, size);
        view.setPadding(0, dp(top), 0, 0);
        list.addView(view);
        return view;
    }

    private EditText addField(LinearLayout list, String title, int inputType) {
        add(list, new TextView(this), title, 16, 16);
        EditText field = new EditText(this);
        field.setInputType(inputType);
        list.addView(field);
        return field;
    }

    private int accentColor() {
        TypedValue value = new TypedValue();
        getTheme().resolveAttribute(android.R.attr.colorAccent, value, true);
        return value.data;
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private static native String nativeDesktops(String filesDir, String libraryDir);

    private static native int nativeChosenDesktop();

    private static native void nativeChooseDesktop(int index);

    private static native String nativeName();

    // These return what is wrong, or null.

    private static native String nativeChooseName(String name);

    private static native String nativeCheckPassword(String password);

    private static native String nativeChangePassword(String password);
}
