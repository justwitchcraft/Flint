package app.flint;

import android.content.Context;
import android.content.SharedPreferences;
import java.io.File;

/** What was chosen, and where the notes are. */
final class Prefs {
    private final Context context;
    final SharedPreferences all;

    Prefs(Context context) {
        this.context = context;
        all = context.getSharedPreferences("flint", Context.MODE_PRIVATE);
    }

    /** The folder with the notes, or nothing before one was chosen. */
    File root() {
        String root = all.getString("root", null);
        return root == null ? null : new File(root);
    }

    void root(File root) {
        all.edit().putString("root", root.getPath()).remove("note").commit();
    }

    /** A folder that belongs to Flint. It needs no permission. */
    File own() {
        return new File(context.getFilesDir(), "Notes");
    }

    /** Where things about a folder are kept that do not belong into it. */
    File state(File root) {
        String name = root.getName() + "-" + Integer.toHexString(root.getPath().hashCode());
        return new File(context.getFilesDir(), "state/" + name);
    }

    /** Dark, light, or empty for what the system does. */
    String theme() {
        return all.getString("theme", "");
    }

    int accent() {
        return all.getInt("accent", Look.ACCENTS[0]);
    }

    float size() {
        return all.getFloat("size", 16.5f);
    }
}
