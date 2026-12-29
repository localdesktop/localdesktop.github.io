package io.github.localdesktop;

import android.app.Activity;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.text.TextUtils;
import android.util.Log;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** The apps that Android's home screen shows, for our launcher. */
final class AndroidApps {
    /** In pixels. */
    private static final int PICTURE = 192;

    private AndroidApps() {}

    /**
     * The activity, the name and the picture of each, with null characters in between. The pictures
     * stay in {@code folder} until an app changes. None unless they are {@code wanted}, or we are
     * the Home app, from which nothing else would open them.
     */
    static synchronized String list(Activity activity, String folder, boolean wanted) {
        PackageManager packages = activity.getPackageManager();
        ResolveInfo home = packages.resolveActivity(new Intent(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_HOME), PackageManager.MATCH_DEFAULT_ONLY);
        if (!wanted && (home == null
                || !home.activityInfo.packageName.equals(activity.getPackageName()))) {
            return "";
        }
        Intent launcher = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        List<String> list = new ArrayList<>();
        Set<String> pictures = new HashSet<>();
        for (ResolveInfo app : packages.queryIntentActivities(launcher, 0)) {
            ActivityInfo info = app.activityInfo;
            if (info.packageName.equals(activity.getPackageName())) {
                continue;
            }
            String id = new ComponentName(info.packageName, info.name).flattenToShortString();
            try {
                long changed = packages.getPackageInfo(info.packageName, 0).lastUpdateTime;
                String name = id.replace('/', ' ') + " " + changed + ".png";
                File picture = new File(folder, name);
                if (!picture.exists()) {
                    draw(app.loadIcon(packages), picture);
                }
                pictures.add(name);
                list.add(id);
                list.add(app.loadLabel(packages).toString());
                list.add(picture.getPath());
            } catch (IOException | PackageManager.NameNotFoundException | RuntimeException e) {
                Log.w("AndroidApps", "Failed to read " + id, e);
            }
        }
        for (File picture : new File(folder).listFiles()) {
            if (!pictures.contains(picture.getName())) {
                picture.delete();
            }
        }
        return TextUtils.join("\0", list);
    }

    private static void draw(Drawable icon, File picture) throws IOException {
        Bitmap bitmap = Bitmap.createBitmap(PICTURE, PICTURE, Bitmap.Config.ARGB_8888);
        icon.setBounds(0, 0, PICTURE, PICTURE);
        icon.draw(new Canvas(bitmap));
        // We may be ended at any time, and half a picture would stay.
        File part = new File(picture.getPath() + ".part");
        try (FileOutputStream file = new FileOutputStream(part)) {
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, file);
        }
        part.renameTo(picture);
    }

    static void start(Activity activity, String id) {
        activity.startActivity(beside(activity, new Intent(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER)
                .setComponent(ComponentName.unflattenFromString(id))
                .addFlags(Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED)));
    }

    /** Lets it open next to us if there is room, and never as a part of us. */
    static Intent beside(Activity activity, Intent intent) {
        if (activity.getResources().getConfiguration().smallestScreenWidthDp >= 600) {
            intent.addFlags(Intent.FLAG_ACTIVITY_LAUNCH_ADJACENT);
        }
        return intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
    }
}
