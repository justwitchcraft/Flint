package app.flint;

import android.app.AlertDialog;
import android.content.Intent;
import android.graphics.Bitmap;
import android.text.InputType;
import android.text.Layout;
import android.text.TextUtils;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.File;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import org.json.JSONArray;
import org.json.JSONObject;

/** A note, to read and to write. A tap puts the cursor into it. */
final class NoteScreen extends Screen implements Editor.Host {
    String path;
    /** The text as it is in the file, as far as this screen knows. */
    private String base;
    private int at;
    private boolean fresh;
    private boolean saving;

    private final EditText title;
    private final Editor editor;
    private final ScrollView scroll;
    private final View tools;
    private final HorizontalScrollView names;
    private final LinearLayout found;
    private final Runnable save = this::save;

    /** `at` is a place to go to, or -1. The name of a fresh note can be typed at once. */
    NoteScreen(Main app, String path, int at, boolean fresh) {
        super(app);
        this.path = path;
        this.at = at;
        this.fresh = fresh;
        LinearLayout page = look.column();
        LinearLayout head = look.row();
        head.setPadding(look.dp(6), look.dp(4), look.dp(6), 0);
        head.addView(look.icon(R.drawable.back, "Back", look.muted, app::back));
        head.addView(new View(app), Look.size(0, 1, 1));
        ImageView more = look.icon(R.drawable.more, "More", look.muted, null);
        more.setOnClickListener(this::menu);
        head.addView(more);
        page.addView(head, Look.wide());

        LinearLayout body = look.column();
        body.setPadding(look.dp(20), 0, look.dp(20), 0);
        title = look.field("Name");
        title.setBackground(null);
        title.setPadding(0, look.dp(4), 0, look.dp(10));
        title.setTextSize(25);
        title.setTypeface(Look.bold());
        title.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        title.setTypeface(Look.bold());
        title.setSingleLine(false);
        title.setHorizontallyScrolling(false);
        title.setMaxLines(5);
        title.setImeOptions(EditorInfo.IME_ACTION_NEXT);
        title.setOnEditorActionListener((v, action, e) -> {
            app.keyboard(editorView());
            return true;
        });
        title.setOnFocusChangeListener((v, on) -> {
            if (!on) {
                rename();
            }
        });
        body.addView(title, Look.wide());
        editor = new Editor(app, look);
        editor.host(this);
        editor.setPadding(0, 0, 0, look.dp(160));
        body.addView(editor, Look.wide());
        scroll = new ScrollView(app);
        scroll.setFillViewport(true);
        scroll.setVerticalScrollBarEnabled(false);
        // The part below a short note belongs to it as well.
        body.setOnClickListener(v -> {
            editor.setSelection(editor.length());
            app.keyboard(editor);
        });
        scroll.addView(body);
        page.addView(scroll, Look.size(-1, 0, 1));

        found = look.row();
        found.setPadding(look.dp(8), look.dp(6), look.dp(8), look.dp(6));
        names = new HorizontalScrollView(app);
        names.setHorizontalScrollBarEnabled(false);
        names.addView(found);
        names.setVisibility(View.GONE);
        page.addView(names, Look.wide());
        tools = tools();
        tools.setVisibility(View.GONE);
        page.addView(tools, Look.size(-1, look.dp(50), 0));
        view = page;
    }

    private View editorView() {
        return editor;
    }

    @Override
    boolean bar() {
        return false;
    }

    /** The buttons above the keyboard. */
    private View tools() {
        LinearLayout row = look.row();
        tool(row, R.drawable.undo, "Undo", () -> editor.back(false));
        tool(row, R.drawable.redo, "Redo", () -> editor.back(true));
        tool(row, R.drawable.tasks, "Task", () -> editor.run("task"));
        tool(row, R.drawable.bullet, "List", () -> editor.run("bullet"));
        tool(row, R.drawable.heading, "Heading", () -> editor.run("heading"));
        tool(row, R.drawable.bold, "Bold", () -> editor.run("bold"));
        tool(row, R.drawable.italic, "Italic", () -> editor.run("italic"));
        tool(row, R.drawable.link, "Link to a note", this::link);
        tool(row, R.drawable.picture, "Picture", this::picture);
        tool(row, R.drawable.higher, "Move out", () -> editor.run("higher"));
        tool(row, R.drawable.deeper, "Move in", () -> editor.run("deeper"));
        tool(row, R.drawable.number, "Numbered list", () -> editor.run("number"));
        tool(row, R.drawable.quote, "Quote", () -> editor.run("quote"));
        tool(row, R.drawable.highlight, "Highlight", () -> editor.run("highlight"));
        tool(row, R.drawable.code, "Code", () -> editor.run("code"));
        HorizontalScrollView v = new HorizontalScrollView(app);
        v.setHorizontalScrollBarEnabled(false);
        v.setBackgroundColor(look.inset);
        v.addView(row);
        return v;
    }

    private void tool(LinearLayout row, int icon, String says, Runnable then) {
        ImageView v = look.icon(icon, says, look.text, then);
        v.setFocusable(false);
        row.addView(v, Look.size(look.dp(46), look.dp(50), 0));
    }

    // Reading and writing

    @Override
    void shown() {
        if (base != null) {
            save();
            return;
        }
        Core.ask(Core.question("read", "path", path), a -> {
            if (base != null) {
                return;
            }
            if (a.has("error")) {
                // For example since it was open the last time.
                if (app.top() == this) {
                    app.back();
                }
                return;
            }
            base = a.optString("text");
            title.setText(a.optString("name"));
            editor.open(base);
            if (fresh) {
                title.selectAll();
                app.keyboard(title);
            } else if (at >= 0) {
                scroll.post(this::jump);
            } else if (base.isEmpty()) {
                app.keyboard(editor);
            }
        });
    }

    /** Shows the line that something was found in. */
    private void jump() {
        Layout layout = editor.getLayout();
        if (layout == null) {
            return;
        }
        int line = layout.getLineForOffset(Math.min(at, editor.length()));
        scroll.scrollTo(0, Math.max(0, editor.getTop() + layout.getLineTop(line) - look.dp(90)));
        at = -1;
    }

    @Override
    void hidden() {
        rename();
        save();
    }

    @Override
    void changed() {
        save();
    }

    @Override
    public void typed() {
        editor.removeCallbacks(save);
        editor.postDelayed(save, 700);
        moved();
    }

    /** Writes the note, and takes over what changed in its file since it was read. */
    private void save() {
        editor.removeCallbacks(save);
        if (base == null || saving) {
            if (saving) {
                editor.postDelayed(save, 200);
            }
            return;
        }
        saving = true;
        String sent = editor.source();
        app.askAlways(Core.question("save", "path", path, "base", base, "text", sent), a -> {
            saving = false;
            if (a.has("error")) {
                // Nothing is lost as long as this is open, so try again.
                editor.postDelayed(save, 5000);
                return;
            }
            if (a.optBoolean("gone")) {
                if (app.top() == this) {
                    base = null;
                    app.say("This note was deleted on another device");
                    app.back();
                }
                return;
            }
            place(a);
            String now = a.optString("text");
            if (editor.source().equals(sent)) {
                editor.replace(now);
                base = now;
            } else {
                // Something was typed in the meantime. It is joined with the rest next time.
                base = sent;
                editor.postDelayed(save, 300);
            }
        });
    }

    /** The note may have another name by now. */
    private void place(JSONObject a) {
        if (!path.equals(a.optString("path"))) {
            path = a.optString("path");
            if (!title.isFocused()) {
                title.setText(a.optString("name"));
            }
            if (app.top() == this) {
                app.prefs.all.edit().putString("note", path).apply();
            }
        }
    }

    private void rename() {
        String name = title.getText().toString().trim();
        String old = path.substring(path.lastIndexOf('/') + 1).replaceFirst("(?i)\\.md$", "");
        if (base == null || name.equals(old)) {
            return;
        }
        if (name.isEmpty()) {
            title.setText(old);
            return;
        }
        // Links in this very note may change with its name, so it is written first.
        save();
        app.askAlways(Core.question("rename", "path", path, "name", name), a -> {
            if (a.has("error")) {
                title.setText(old);
                return;
            }
            place(a);
            title.setText(a.optString("name"));
            save();
        });
    }

    // Links and pictures

    /** The part of a link before the cursor that was typed already, or nothing. */
    private String typing() {
        int end = editor.getSelectionEnd();
        if (!editor.isFocused() || end < 2 || end != editor.getSelectionStart()) {
            return null;
        }
        String text = editor.source();
        int start = text.lastIndexOf("[[", end - 1);
        if (start < 0 || start + 2 > end) {
            return null;
        }
        String part = text.substring(start + 2, end);
        return part.length() > 60 || part.matches("(?s).*[\\]\\n|#].*") ? null : part;
    }

    @Override
    public void moved() {
        tools.setVisibility(editor.isFocused() ? View.VISIBLE : View.GONE);
        String part = typing();
        if (part == null) {
            names.setVisibility(View.GONE);
            return;
        }
        app.ask(Core.question("names", "text", part), a -> {
            if (!part.equals(typing())) {
                return;
            }
            found.removeAllViews();
            JSONArray all = a.optJSONArray("names");
            for (int i = 0; i < all.length(); i++) {
                JSONObject it = all.optJSONObject(i);
                TextView v = look.text(it.optString("name"), 14.5f, look.text);
                v.setSingleLine();
                v.setMaxWidth(look.dp(260));
                v.setEllipsize(TextUtils.TruncateAt.END);
                v.setPadding(look.dp(14), look.dp(9), look.dp(14), look.dp(9));
                v.setBackground(look.touch(look.shape(look.inset, 12), 12));
                v.setOnClickListener(x -> choose(it.optString("link")));
                LinearLayout.LayoutParams p = Look.size(-2, -2, 0);
                p.setMarginEnd(look.dp(8));
                found.addView(v, p);
            }
            names.scrollTo(0, 0);
            names.setVisibility(all.length() > 0 ? View.VISIBLE : View.GONE);
        });
    }

    private void choose(String link) {
        String part = typing();
        if (part != null) {
            int end = editor.getSelectionEnd();
            boolean closed = editor.source().startsWith("]]", end);
            editor.insert(end - part.length(), closed ? end + 2 : end, link + "]]");
        }
    }

    private void link() {
        int start = editor.getSelectionStart(), end = editor.getSelectionEnd();
        String chosen = editor.source().substring(Math.min(start, end), Math.max(start, end));
        editor.insert(Math.min(start, end), Math.max(start, end), "[[" + chosen);
    }

    @Override
    public void follow(int at) {
        app.ask(Core.question("thing", "path", path, "text", editor.source(), "at", at), a -> {
            if (a.has("url")) {
                app.browse(a.optString("url"));
            } else if (a.has("search")) {
                app.push(new SearchScreen(app, a.optString("search")));
            } else if (a.has("file")) {
                Pictures.open(app, new File(a.optString("file")));
            } else if (a.has("missing")) {
                missing(a.optString("missing"));
            } else if (a.has("path")) {
                int to = a.isNull("at") ? -1 : a.optInt("at");
                if (a.optString("path").equals(path)) {
                    this.at = Math.max(0, to);
                    jump();
                } else {
                    app.push(new NoteScreen(app, a.optString("path"), to, false));
                }
            }
        });
    }

    private void missing(String name) {
        new AlertDialog.Builder(app).setTitle(name).setMessage("There is no such note yet.")
                .setPositiveButton("Write it", (d, w) -> {
                    int cut = name.lastIndexOf('/');
                    String folder = cut < 0 ? path.contains("/")
                            ? path.substring(0, path.lastIndexOf('/')) : "" : name.substring(0, cut);
                    app.ask(Core.question("create", "folder", folder,
                            "name", name.substring(cut + 1), "text", ""), a ->
                            app.push(new NoteScreen(app, a.optString("path"), -1, false)));
                })
                .setNegativeButton("Cancel", null).show();
    }

    @Override
    public void find(String source) {
        app.ask(Core.question("picture", "path", path, "text", source), a -> {
            String file = Core.text(a, "file");
            if (file != null) {
                int width = app.getResources().getDisplayMetrics().widthPixels;
                Pictures.read(new File(file), width, picture -> {
                    if (picture != null) {
                        editor.picture(source, picture);
                    }
                });
            }
        });
    }

    @Override
    public void show(Bitmap picture) {
        Pictures.show(app, picture);
    }

    private void picture() {
        app.pick(uri -> Core.work(() -> {
            File copy = new File(app.getCacheDir(), "picture");
            String type = app.getContentResolver().getType(uri);
            String kind = type == null ? "jpg" : type.replaceFirst(".*/", "").replace("jpeg", "jpg");
            String name = "Picture " + new java.text.SimpleDateFormat("yyyy-MM-dd HHmmss",
                    java.util.Locale.ROOT).format(new java.util.Date()) + "." + kind;
            try (InputStream in = app.getContentResolver().openInputStream(uri)) {
                Files.copy(in, copy.toPath(), StandardCopyOption.REPLACE_EXISTING);
            } catch (java.io.IOException | SecurityException e) {
                Core.MAIN.post(() -> app.say("The picture cannot be read"));
                return;
            }
            JSONObject ask = Core.question("attach", "file", copy.getPath(), "name", name,
                    "note", path);
            Core.MAIN.post(() -> app.ask(ask, a -> {
                int end = Math.max(0, editor.getSelectionEnd());
                boolean start = end == 0 || editor.source().charAt(end - 1) == '\n';
                editor.insert(end, end, (start ? "" : "\n") + a.optString("link") + "\n");
            }));
        }));
    }

    // The menu

    private void menu(View at) {
        PopupMenu m = new PopupMenu(app, at);
        item(m, "Links to this note", () -> app.push(new SearchScreen(app, null, path)));
        item(m, "Older versions", this::versions);
        item(m, "Share", this::share);
        item(m, "Move", () -> {
            save();
            app.move(path, to -> {
                path = to;
                app.prefs.all.edit().putString("note", path).apply();
                save();
            });
        });
        item(m, "Move to trash", () -> {
            save();
            app.trash(path, () -> {
                base = null;
                if (app.top() == this) {
                    app.back();
                }
            });
        });
        m.show();
    }

    private static void item(PopupMenu m, String name, Runnable then) {
        m.getMenu().add(name).setOnMenuItemClickListener(x -> {
            then.run();
            return true;
        });
    }

    private void share() {
        Intent i = new Intent(Intent.ACTION_SEND).setType("text/plain");
        i.putExtra(Intent.EXTRA_SUBJECT, title.getText().toString());
        i.putExtra(Intent.EXTRA_TEXT, editor.source());
        app.startActivity(Intent.createChooser(i, null));
    }

    private void versions() {
        save();
        app.ask(Core.question("versions", "path", path), a -> {
            JSONArray all = a.optJSONArray("versions");
            if (all.length() == 0) {
                app.say("There are no older versions yet");
                return;
            }
            String[] when = new String[all.length()];
            for (int i = 0; i < when.length; i++) {
                when[i] = all.optJSONObject(i).optString("when");
            }
            new AlertDialog.Builder(app).setTitle("Older versions").setItems(when, (d, i) ->
                    version(when[i], new File(all.optJSONObject(i).optString("file")))).show();
        });
    }

    private void version(String when, File file) {
        String text;
        try {
            text = new String(Files.readAllBytes(file.toPath()),
                    java.nio.charset.StandardCharsets.UTF_8);
        } catch (java.io.IOException e) {
            app.say("This version cannot be read");
            return;
        }
        Editor shown = new Editor(app, look);
        shown.open(text);
        shown.setKeyListener(null);
        shown.setFocusable(false);
        shown.setPadding(look.dp(22), look.dp(12), look.dp(22), look.dp(12));
        ScrollView all = new ScrollView(app);
        all.addView(shown);
        new AlertDialog.Builder(app).setTitle(when).setView(all)
                .setPositiveButton("Restore", (d, w) -> {
                    editor.replace(text);
                    save();
                    app.say("Restored", "Undo", () -> editor.back(false));
                })
                .setNegativeButton("Close", null).show();
    }
}
