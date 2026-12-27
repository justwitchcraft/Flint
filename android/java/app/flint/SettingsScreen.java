package app.flint;

import android.app.AlertDialog;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.Iterator;
import org.json.JSONObject;

/** Syncing, looks, and where the notes are. */
final class SettingsScreen extends Screen {
    private final LinearLayout sync;
    private TextView state;
    private TextView problems;
    /** What the part about syncing shows: nothing yet, a server, or fields for one. */
    private String shown = "?";

    SettingsScreen(Main app) {
        super(app);
        LinearLayout page = look.column();
        LinearLayout head = look.row();
        head.setPadding(look.dp(6), look.dp(8), look.dp(6), look.dp(4));
        head.addView(look.icon(R.drawable.back, "Back", look.muted, app::back));
        head.addView(look.title("Settings", 21), Look.size(0, -2, 1));
        page.addView(head, Look.wide());
        LinearLayout body = look.column();
        body.setPadding(0, 0, 0, look.dp(40));
        sync = look.column();
        body.addView(look.heading("Sync"));
        body.addView(sync, inside());
        looks(body);
        body.addView(look.heading("Folder"));
        boolean own = app.prefs.own().equals(app.prefs.root());
        body.addView(look.text(own ? "The notes are inside of Flint. They are deleted together "
                + "with the app, unless they are on a server as well."
                : app.prefs.root().getPath(), 14.5f, look.muted), inside());
        LinearLayout.LayoutParams p = inside();
        p.topMargin = look.dp(12);
        body.addView(look.button("Open another folder", false, () -> Folders.choose(app)), p);
        if (!own) {
            LinearLayout.LayoutParams q = inside();
            q.topMargin = look.dp(8);
            body.addView(look.button("Open the notes inside of Flint", false, () ->
                    Folders.open(app, app.prefs.own(), true)), q);
        }
        body.addView(look.heading("About"));
        TextView about = look.text("Flint " + version(), 14.5f, look.muted);
        body.addView(about, inside());
        TextView link = look.text("github.com/justwitchcraft/Flint", 14.5f, look.accent);
        link.setPadding(0, look.dp(6), 0, look.dp(6));
        link.setOnClickListener(x -> app.browse("https://github.com/justwitchcraft/Flint"));
        body.addView(link, inside());
        ScrollView scroll = new ScrollView(app);
        scroll.setVerticalScrollBarEnabled(false);
        scroll.addView(body);
        page.addView(scroll, Look.size(-1, 0, 1));
        view = page;
        status(app.status);
    }

    private String version() {
        try {
            return app.getPackageManager().getPackageInfo(app.getPackageName(), 0).versionName;
        } catch (android.content.pm.PackageManager.NameNotFoundException e) {
            return "";
        }
    }

    private LinearLayout.LayoutParams inside() {
        LinearLayout.LayoutParams p = Look.wide();
        p.setMarginStart(look.dp(20));
        p.setMarginEnd(look.dp(20));
        return p;
    }

    @Override
    boolean bar() {
        return false;
    }

    // Syncing

    @Override
    void status(JSONObject s) {
        String address = Core.text(s, "address");
        if (!String.valueOf(address).equals(shown)) {
            shown = String.valueOf(address);
            sync.removeAllViews();
            if (address == null) {
                Server.fields(app, sync, "", x -> {});
            } else {
                connected(address);
            }
        }
        if (address != null) {
            boolean trouble = s.optString("state").equals("trouble");
            state.setText(s.optString("text"));
            state.setTextColor(trouble ? look.red : look.muted);
            StringBuilder all = new StringBuilder();
            JSONObject files = s.optJSONObject("problems");
            for (Iterator<String> i = files == null ? java.util.Collections.emptyIterator()
                    : files.keys(); i.hasNext();) {
                String file = i.next();
                all.append(all.length() == 0 ? "" : "\n").append("Left alone: ").append(file)
                        .append(". ").append(files.optString(file));
            }
            problems.setText(all);
            problems.setVisibility(all.length() == 0 ? View.GONE : View.VISIBLE);
        }
    }

    private void connected(String address) {
        sync.addView(look.title(address, 17));
        state = look.text("", 14.5f, look.muted);
        state.setPadding(0, look.dp(4), 0, 0);
        sync.addView(state);
        problems = look.text("", 13.5f, look.amber);
        problems.setPadding(0, look.dp(8), 0, 0);
        sync.addView(problems);
        LinearLayout row = look.row();
        row.addView(look.button("Sync now", false, () ->
                Core.ask(Core.question("now"), x -> {})), Look.size(0, -2, 1));
        LinearLayout.LayoutParams p = Look.size(0, -2, 1);
        p.setMarginStart(look.dp(8));
        row.addView(look.button("Change", false, () -> {
            sync.removeAllViews();
            Server.fields(app, sync, address, x -> {
                shown = "?";
                status(app.status);
            });
            // Whatever happens next, these fields are replaced only by a new connection.
            state = look.text("", 1, look.muted);
            problems = look.text("", 1, look.muted);
        }), p);
        sync.addView(row, look.below(14));
        sync.addView(look.button("Disconnect", false, () -> new AlertDialog.Builder(app)
                .setTitle("Disconnect?")
                .setMessage("All notes stay here and on the server.")
                .setPositiveButton("Disconnect", (d, w) ->
                        app.ask(Core.question("disconnect"), app::told))
                .setNegativeButton("Cancel", null).show()), look.below(8));
    }

    // Looks

    private void looks(LinearLayout body) {
        body.addView(look.heading("Looks"));
        LinearLayout themes = look.row();
        themes.setBackground(look.shape(look.inset, 14));
        themes.setPadding(look.dp(4), look.dp(4), look.dp(4), look.dp(4));
        String[][] all = {{"", "System"}, {"light", "Light"}, {"dark", "Dark"}};
        for (String[] t : all) {
            boolean on = app.prefs.theme().equals(t[0]);
            TextView v = look.text(t[1], 14.5f, on ? look.text : look.muted);
            v.setTypeface(Look.medium());
            v.setGravity(Gravity.CENTER);
            v.setSelected(on);
            v.setBackground(look.touch(on ? look.shape(look.line, 11) : null, 11));
            v.setOnClickListener(x -> choose(() ->
                    app.prefs.all.edit().putString("theme", t[0]).commit()));
            themes.addView(v, Look.size(0, look.dp(42), 1));
        }
        body.addView(themes, inside());

        LinearLayout colors = look.row();
        String[] names = {"Violet", "Ember", "Rose", "Sky", "Moss", "Gold"};
        for (int i = 0; i < Look.ACCENTS.length; i++) {
            int color = Look.ACCENTS[i];
            boolean on = app.prefs.accent() == color;
            View dot = new View(app);
            android.graphics.drawable.GradientDrawable d = look.shape(color, 15);
            if (on) {
                d.setStroke(look.dp(3), look.text);
            }
            dot.setBackground(new android.graphics.drawable.InsetDrawable(d, look.dp(8)));
            dot.setContentDescription(names[i]);
            dot.setOnClickListener(x -> choose(() ->
                    app.prefs.all.edit().putInt("accent", color).commit()));
            colors.addView(dot, Look.size(look.dp(46), look.dp(46), 0));
        }
        LinearLayout.LayoutParams p = inside();
        p.setMarginStart(look.dp(12));
        p.topMargin = look.dp(10);
        body.addView(colors, p);

        LinearLayout size = look.row();
        size.addView(look.text("Text size", 16, look.text), Look.size(0, -2, 1));
        TextView now = look.text(number(app.prefs.size()), 16, look.muted);
        now.setGravity(Gravity.CENTER);
        size.addView(step("\u2212", "Smaller", -1, now));
        size.addView(now, Look.size(look.dp(52), -2, 0));
        size.addView(step("+", "Larger", 1, now));
        p = inside();
        p.topMargin = look.dp(8);
        body.addView(size, p);
    }

    private static String number(float size) {
        return String.format(java.util.Locale.ROOT, "%.1f", size);
    }

    private View step(String sign, String says, float by, TextView now) {
        TextView v = look.text(sign, 20, look.text);
        v.setGravity(Gravity.CENTER);
        v.setContentDescription(says);
        v.setBackground(look.touch(look.shape(look.inset, 14), 14));
        v.setLayoutParams(Look.size(look.dp(46), look.dp(44), 0));
        v.setOnClickListener(x -> {
            float size = Math.max(12.5f, Math.min(26.5f, app.prefs.size() + by));
            app.prefs.all.edit().putFloat("size", size).apply();
            app.look = new Look(app, app.prefs);
            now.setText(number(size));
        });
        return v;
    }

    private void choose(Runnable what) {
        what.run();
        app.recreate();
    }

    /** Fields for the address and the key of a server. */
    static final class Server {
        private Server() {}

        static void fields(Main app, LinearLayout into, String old, java.util.function.Consumer<JSONObject> then) {
            Look look = app.look;
            into.addView(look.text(old.isEmpty()
                    ? "Keep these notes the same as on your own server. A computer with Flint shows "
                    + "its address and key in Settings, Sync."
                    : "Leave the key empty if only the address is different.", 14.5f, look.muted));
            EditText address = look.field("Address, such as 192.168.1.20");
            address.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
            address.setTypeface(Look.regular());
            address.setText(old);
            into.addView(address, look.below(12));
            EditText key = look.field("Key");
            key.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
                    | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                    | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
            key.setTypeface(Look.regular());
            into.addView(key, look.below(8));
            TextView wrong = look.text("", 14, look.red);
            wrong.setPadding(0, look.dp(8), 0, 0);
            wrong.setVisibility(View.GONE);
            into.addView(wrong);
            TextView[] button = new TextView[1];
            button[0] = look.button("Connect", true, () -> {
                app.keyboard(null);
                button[0].setEnabled(false);
                button[0].setText("Calling the server");
                wrong.setVisibility(View.GONE);
                Core.askFar(Core.question("connect", "address", address.getText().toString(),
                        "key", key.getText().toString()), a -> {
                    button[0].setEnabled(true);
                    button[0].setText("Connect");
                    String why = Core.text(a, "error");
                    if (why != null) {
                        wrong.setText(why);
                        wrong.setVisibility(View.VISIBLE);
                    } else {
                        app.told(a);
                        then.accept(a);
                    }
                });
            });
            into.addView(button[0], look.below(12));
        }
    }
}
