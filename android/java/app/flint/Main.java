package app.flint;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.content.res.Configuration;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.view.inputmethod.InputMethodManager;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.window.OnBackInvokedDispatcher;
import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
import org.json.JSONObject;

/** The only window of Flint. It holds the screens and keeps the folder in step with its server. */
public final class Main extends Activity {
    private static final int PICTURE = 1;

    Prefs prefs;
    Look look;
    /** Whether the day is written into tasks that are done. */
    boolean dated;
    JSONObject status = new JSONObject();

    private LinearLayout all;
    private FrameLayout place;
    private LinearLayout bar;
    private View toast;
    private final List<Screen> screens = new ArrayList<>();
    private boolean here, open;
    private int turn;
    private Consumer<Uri> picked;
    private AlertDialog question;
    private Intent wish;

    @Override
    protected void attachBaseContext(Context base) {
        String theme = new Prefs(base).theme();
        if (!theme.isEmpty()) {
            Configuration c = new Configuration();
            c.uiMode = theme.equals("dark")
                    ? Configuration.UI_MODE_NIGHT_YES : Configuration.UI_MODE_NIGHT_NO;
            applyOverrideConfiguration(c);
        }
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        prefs = new Prefs(this);
        look = new Look(this, prefs);
        all = look.column();
        all.setBackgroundColor(look.page);
        place = new FrameLayout(this);
        bar = look.row();
        all.addView(place, Look.size(-1, 0, 1));
        all.addView(bar, Look.size(-1, look.dp(60), 0));
        FrameLayout window = new FrameLayout(this);
        window.addView(all);
        setContentView(window);
        room();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::back);
        }
        if (saved == null) {
            wish = getIntent();
        }
        if (prefs.root() == null) {
            only(new WelcomeScreen(this));
        } else {
            String note = prefs.all.getString("note", null);
            only(new FolderScreen(this, ""));
            String folder = saved == null ? "" : saved.getString("folder", "");
            if (!folder.isEmpty()) {
                push(new FolderScreen(this, folder));
            }
            if (saved != null && saved.getBoolean("settings")) {
                push(new SettingsScreen(this));
            } else if (note != null && (saved != null || plain(getIntent()))) {
                push(new NoteScreen(this, note, -1, false));
            }
        }
    }

    /** A change of the colors begins anew, which should not lead anywhere else. */
    @Override
    protected void onSaveInstanceState(Bundle to) {
        super.onSaveInstanceState(to);
        to.putBoolean("settings", top() instanceof SettingsScreen);
        for (Screen s : screens) {
            if (s instanceof FolderScreen f) {
                to.putString("folder", f.path);
            }
        }
    }

    private static boolean plain(Intent i) {
        return i == null || Intent.ACTION_MAIN.equals(i.getAction());
    }

    /** Keeps everything clear of the bars of the system and of the keyboard. */
    @SuppressWarnings("deprecation")
    private void room() {
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
        }
        all.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Insets i = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return WindowInsets.CONSUMED;
            }
            v.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            return insets.consumeSystemWindowInsets();
        });
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        wish = intent;
        if (open) {
            fulfil();
        }
    }

    @Override
    protected void onStart() {
        super.onStart();
        here = true;
        begin(false);
    }

    @Override
    protected void onStop() {
        super.onStop();
        here = false;
        open = false;
        turn++;
        if (!screens.isEmpty()) {
            top().hidden();
        }
        if (prefs.root() != null) {
            Context app = getApplicationContext();
            Core.ask(Core.question("leave", "seconds", 20), answer ->
                    SyncJob.plan(app, answer.optBoolean("connected")));
        }
    }

    /** Opens the folder, or looks whether something in it changed. */
    void begin(boolean make) {
        File root = prefs.root();
        if (root == null) {
            return;
        }
        int mine = ++turn;
        Core.ask(Core.open(root, prefs.state(root), make || root.equals(prefs.own())), answer -> {
            if (mine != turn) {
                return;
            }
            String wrong = Core.text(answer, "error");
            if (wrong != null) {
                say(wrong);
                only(new WelcomeScreen(this));
                return;
            }
            open = true;
            top().shown();
            told(answer);
            listen(mine);
            fulfil();
        });
    }

    /** Waits for news about syncing for as long as Flint can be seen. */
    private void listen(int mine) {
        Thread ear = new Thread(() -> {
            long since = 0;
            while (mine == turn) {
                since = Core.now(Core.question("wait", "since", since)).optLong("news");
                if (mine == turn) {
                    Core.ask(Core.question("status"), answer -> {
                        if (mine == turn) {
                            told(answer);
                        }
                    });
                }
                try {
                    // Progress is told more often than anybody can read.
                    Thread.sleep(120);
                } catch (InterruptedException e) {
                    return;
                }
            }
        });
        ear.setDaemon(true);
        ear.start();
    }

    /** Shows how syncing goes, and asks what only a person can decide. */
    void told(JSONObject now) {
        if (now.has("error")) {
            return;
        }
        status = now;
        dated = now.optBoolean("dated");
        String say = Core.text(now, "say");
        if (say != null) {
            say(say);
        }
        if (now.optBoolean("changed")) {
            Core.ask(Core.question("refresh"), x -> top().changed());
        }
        top().status(now);
        JSONObject ask = now.optJSONObject("ask");
        if (ask == null || !here || question != null) {
            return;
        }
        boolean gone = ask.optBoolean("gone");
        AlertDialog.Builder b = new AlertDialog.Builder(this)
                .setTitle(gone ? "Many files are gone" : "Join both folders?")
                .setMessage(ask.optString("text") + (gone ? "" : " Nothing gets lost."))
                .setPositiveButton(gone ? "Remove them everywhere" : "Join", (d, w) -> reply(false))
                .setNegativeButton("Not now", null)
                .setOnDismissListener(d -> question = null);
        if (gone) {
            b.setNeutralButton("Bring them back", (d, w) -> reply(true));
        }
        question = b.show();
    }

    private void reply(boolean back) {
        Core.ask(Core.question("reply", "back", back), x -> {});
    }

    /** Does what another app or a shortcut asked for. */
    private void fulfil() {
        Intent i = wish;
        wish = null;
        String action = i == null || i.getAction() == null ? "" : i.getAction();
        switch (action) {
            case "app.flint.NEW" -> create("");
            case "app.flint.TODAY" -> today();
            case Intent.ACTION_SEND -> {
                CharSequence text = i.getCharSequenceExtra(Intent.EXTRA_TEXT);
                String title = i.getStringExtra(Intent.EXTRA_SUBJECT);
                if (text != null) {
                    boolean named = title != null && !title.isBlank() && !text.toString().contains(title);
                    ask(Core.question("add", "text", named ? title + " " + text : text.toString()),
                            x -> top().changed());
                }
            }
            default -> {}
        }
    }

    // Screens

    Screen top() {
        return screens.get(screens.size() - 1);
    }

    /** Leaves everything else behind. */
    void only(Screen s) {
        if (!screens.isEmpty()) {
            top().hidden();
        }
        screens.clear();
        screens.add(s);
        show();
    }

    void push(Screen s) {
        if (!screens.isEmpty()) {
            top().hidden();
        }
        screens.add(s);
        show();
    }

    void back() {
        if (screens.size() > 1) {
            top().hidden();
            screens.remove(screens.size() - 1);
            show();
        } else if (top() instanceof FolderScreen || top() instanceof WelcomeScreen) {
            moveTaskToBack(true);
        } else {
            only(prefs.root() == null ? new WelcomeScreen(this) : new FolderScreen(this, ""));
        }
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        back();
    }

    private void show() {
        keyboard(null);
        Screen s = top();
        place.removeAllViews();
        place.addView(s.view);
        s.view.setAlpha(0);
        s.view.animate().alpha(1).setDuration(130);
        String note = s instanceof NoteScreen n ? n.path : null;
        prefs.all.edit().putString("note", note).apply();
        bar.setVisibility(s.bar() ? View.VISIBLE : View.GONE);
        if (s.bar()) {
            bar();
        }
        if (open) {
            s.shown();
            s.status(status);
        }
    }

    private void bar() {
        bar.removeAllViews();
        Screen s = screens.get(0);
        tab(R.drawable.notes, "Notes", s instanceof FolderScreen,
                () -> only(new FolderScreen(this, "")));
        tab(R.drawable.search, "Search", s instanceof SearchScreen,
                () -> only(new SearchScreen(this, "")));
        tab(R.drawable.tasks, "Tasks", s instanceof TaskScreen, () -> only(new TaskScreen(this)));
        tab(R.drawable.today, "Today", false, this::today);
    }

    private void tab(int icon, String name, boolean on, Runnable then) {
        LinearLayout tab = look.column();
        tab.setGravity(Gravity.CENTER);
        ImageView v = new ImageView(this);
        v.setImageResource(icon);
        v.setColorFilter(on ? look.accent : look.muted);
        TextView t = look.text(name, 11.5f, on ? look.accent : look.muted);
        t.setTypeface(Look.medium());
        t.setPadding(0, look.dp(3), 0, 0);
        tab.addView(v, Look.size(look.dp(24), look.dp(24), 0));
        tab.addView(t, Look.size(-2, -2, 0));
        tab.setBackground(look.touch(null, 16));
        tab.setSelected(on);
        tab.setOnClickListener(x -> then.run());
        bar.addView(tab, Look.size(0, -1, 1));
    }

    // What several screens do

    /** Asks for something that can go wrong, and says so if it does. */
    void ask(JSONObject ask, Consumer<JSONObject> then) {
        Core.ask(ask, answer -> {
            String wrong = Core.text(answer, "error"), say = Core.text(answer, "say");
            if (wrong != null) {
                say(wrong);
                return;
            }
            if (say != null) {
                say(say);
            }
            then.accept(answer);
        });
    }

    /** The same, but also tells `then` about what went wrong. */
    void askAlways(JSONObject ask, Consumer<JSONObject> then) {
        Core.ask(ask, answer -> {
            String wrong = Core.text(answer, "error"), say = Core.text(answer, "say");
            if (wrong != null || say != null) {
                say(wrong != null ? wrong : say);
            }
            then.accept(answer);
        });
    }

    void create(String folder) {
        ask(Core.question("create", "folder", folder, "name", "Untitled", "text", ""), a ->
                push(new NoteScreen(this, a.optString("path"), -1, true)));
    }

    void today() {
        ask(Core.question("today"), a -> push(new NoteScreen(this, a.optString("path"), -1, false)));
    }

    void trash(String path, Runnable then) {
        Core.ask(Core.question("trash", "path", path), a -> {
            String wrong = Core.text(a, "error");
            say(wrong == null ? a.optString("say") : wrong, wrong == null ? "Undo" : null, () ->
                    ask(Core.question("undo"), x -> top().changed()));
            if (wrong == null) {
                then.run();
            }
        });
    }

    /** Lets somebody choose a folder for a note or for another folder. */
    void move(String path, Consumer<String> then) {
        ask(Core.question("folder", "path", ""), a -> {
            List<String> names = new ArrayList<>(), folders = new ArrayList<>();
            names.add("Top");
            folders.add("");
            for (int i = 0; i < a.optJSONArray("all").length(); i++) {
                String folder = a.optJSONArray("all").optString(i);
                if (!folder.equals(path) && !folder.startsWith(path + "/")) {
                    folders.add(folder);
                    names.add(folder.replace("/", " \u203a "));
                }
            }
            String name = path.substring(path.lastIndexOf('/') + 1);
            new AlertDialog.Builder(this).setTitle("Move to").setItems(
                    names.toArray(new String[0]), (d, i) -> {
                        String to = folders.get(i).isEmpty() ? name : folders.get(i) + "/" + name;
                        if (!to.equals(path)) {
                            ask(Core.question("move", "path", path, "to", to), x ->
                                    then.accept(x.optString("path")));
                        }
                    }).show();
        });
    }

    /** Asks for a line of text. */
    void line(String title, String old, String hint, String yes, Consumer<String> then) {
        android.widget.EditText field = look.field(hint);
        field.setText(old);
        field.selectAll();
        FrameLayout around = new FrameLayout(this);
        around.setPadding(look.dp(22), look.dp(14), look.dp(22), 0);
        around.addView(field);
        AlertDialog d = new AlertDialog.Builder(this).setTitle(title).setView(around)
                .setPositiveButton(yes, (x, w) -> {
                    String text = field.getText().toString().trim();
                    if (!text.isEmpty()) {
                        then.accept(text);
                    }
                })
                .setNegativeButton("Cancel", null).create();
        d.getWindow().setSoftInputMode(
                android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        d.show();
        field.requestFocus();
    }

    void keyboard(View field) {
        InputMethodManager m = getSystemService(InputMethodManager.class);
        if (field == null) {
            View old = getCurrentFocus();
            if (old != null) {
                old.clearFocus();
            }
            m.hideSoftInputFromWindow(place.getWindowToken(), 0);
        } else {
            field.requestFocus();
            field.post(() -> m.showSoftInput(field, 0));
        }
    }

    void browse(String url) {
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
        } catch (android.content.ActivityNotFoundException e) {
            say("There is no app for this link");
        }
    }

    void say(String what) {
        say(what, null, null);
    }

    /** Says something at the foot of the window, with a button to do something about it. */
    void say(String what, String button, Runnable then) {
        FrameLayout window = (FrameLayout) all.getParent();
        window.removeView(toast);
        LinearLayout row = look.row();
        row.setBackground(look.shape(look.dark ? 0xff3a3742 : 0xff2c2933, 16));
        row.setElevation(look.dp(4));
        TextView t = look.text(what, 14.5f, 0xfff0eef4);
        t.setPadding(look.dp(18), look.dp(14), look.dp(18), look.dp(14));
        row.addView(t, Look.size(0, -2, 1));
        View mine = row;
        if (button != null) {
            TextView b = look.text(button, 14.5f, Look.mix(prefs.accent(), 0xffffffff, 0.25f));
            b.setTypeface(Look.bold());
            b.setPadding(look.dp(14), look.dp(14), look.dp(20), look.dp(14));
            b.setOnClickListener(x -> {
                window.removeView(mine);
                then.run();
            });
            row.addView(b);
        }
        FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM);
        int side = look.dp(14);
        p.setMargins(side, 0, side, all.getPaddingBottom() + look.dp(72));
        window.addView(row, p);
        toast = row;
        row.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        row.postDelayed(() -> window.removeView(mine), button == null ? 4000 : 6500);
    }

    void pick(Consumer<Uri> then) {
        picked = then;
        Intent i = new Intent(Intent.ACTION_GET_CONTENT).setType("image/*");
        i.addCategory(Intent.CATEGORY_OPENABLE);
        startActivityForResult(i, PICTURE);
    }

    @Override
    protected void onActivityResult(int what, int result, Intent data) {
        if (what == PICTURE && result == RESULT_OK && data != null && picked != null) {
            picked.accept(data.getData());
        }
        picked = null;
    }
}
