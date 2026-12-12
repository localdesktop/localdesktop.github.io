-keep class io.github.localdesktop.KeyboardShortcutsPrompt {
    public static void showIfNeeded(android.app.Activity);
}

-keep class io.github.localdesktop.ExternalDisplay {
    public static void start(android.app.Activity);
    public static void background(android.app.Activity);
    public static void showKeyboard(android.app.Activity);
    public static void stop(android.app.Activity);
    native <methods>;
}

-keep class io.github.localdesktop.TrackpadControls {
    native <methods>;
}

-keep class io.github.localdesktop.PhoneKeyboard {
    native <methods>;
}

-keep class io.github.localdesktop.SetupWebView {
    public static void show(android.app.Activity, java.lang.String);
}

-keep class io.github.localdesktop.WirelessDisplay {
    public static void bindActivity(android.app.Activity);
    public static void showPairingDialog(android.app.Activity);
    public static void startEncoder(android.app.Activity, int, int, int, int);
    public static void stopEncoder(android.app.Activity);
    public static void requestKeyFrame();
    public static void onStatusChanged(android.app.Activity, boolean, int, java.lang.String, java.lang.String, boolean, int, int, boolean);
    public static java.lang.String getLocalIpv4Csv();
    native <methods>;
}

-keep class io.github.localdesktop.WirelessAudioEncoder {
    public static boolean start(int, int);
    public static void feedPcm(byte[], long);
    public static void stop();
    native <methods>;
}

-keep class io.github.localdesktop.WirelessDisplayService { *; }
-keep class io.github.localdesktop.WirelessDisplayTileService { *; }
