package app.flint;

import android.Manifest;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.Settings;
import java.io.File;
import java.util.Arrays;

/** Opens folders that other apps can see as well, such as one that was used with Obsidian. */
final class Folders {
    private Folders() {}

    static void open(Main app, File folder, boolean make) {
        app.prefs.root(folder);
        app.only(new FolderScreen(app, ""));
        app.begin(make);
    }

    static void choose(Main app) {
        if (Build.VERSION.SDK_INT >= 30 && !Environment.isExternalStorageManager()) {
            explain(app, () -> app.startActivity(
                    new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                            Uri.parse("package:" + app.getPackageName()))));
        } else if (Build.VERSION.SDK_INT < 30
                && app.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                != PackageManager.PERMISSION_GRANTED) {
            explain(app, () -> app.requestPermissions(
                    new String[] {Manifest.permission.WRITE_EXTERNAL_STORAGE}, 0));
        } else {
            list(app, Environment.getExternalStorageDirectory());
        }
    }

    private static void explain(Main app, Runnable then) {
        new AlertDialog.Builder(app).setTitle("Flint needs access to files")
                .setMessage("Android only opens folders for apps that may use all files. Flint "
                        + "looks into the folder that you choose and nowhere else. Allow it, then "
                        + "choose the folder.")
                .setPositiveButton("Go on", (d, w) -> then.run())
                .setNegativeButton("Cancel", null).show();
    }

    private static void list(Main app, File dir) {
        File top = Environment.getExternalStorageDirectory();
        File[] inside = dir.listFiles(f -> f.isDirectory() && !f.isHidden());
        File[] all = inside == null ? new File[0] : inside;
        Arrays.sort(all, (a, b) -> a.getName().compareToIgnoreCase(b.getName()));
        String[] names = Arrays.stream(all).map(File::getName).toArray(String[]::new);
        AlertDialog.Builder b = new AlertDialog.Builder(app)
                .setTitle(dir.equals(top) ? "Choose a folder" : dir.getName())
                .setItems(names, (d, i) -> list(app, all[i]));
        if (dir.equals(top)) {
            b.setNegativeButton("Cancel", null);
        } else {
            b.setPositiveButton("Open this folder", (d, w) -> open(app, dir, false));
            b.setNegativeButton("Back", (d, w) -> list(app, dir.getParentFile()));
        }
        b.setNeutralButton("New folder", (d, w) ->
                app.line("New folder", "", "Name", "Add", name -> {
                    File made = new File(dir, name.replace('/', ' '));
                    if (made.isDirectory() || made.mkdir()) {
                        list(app, made);
                    } else {
                        app.say("The folder cannot be made here");
                    }
                }));
        b.show();
    }
}
