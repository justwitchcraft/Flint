package app.flint;

import android.app.AlertDialog;
import android.content.res.ColorStateList;
import android.text.TextUtils;
import android.text.format.DateUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.PopupMenu;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;

/** What is in a folder: other folders, and the notes that changed last. */
final class FolderScreen extends Screen {
    private static final int FOLDER = 0, NOTE = 1, FILE = 2;

    private record Item(int kind, JSONObject it) {}

    final String path;
    private final List<Item> items = new ArrayList<>();
    private final Rows rows = new Rows();
    private final TextView empty;
    private final ImageView cloud;

    FolderScreen(Main app, String path) {
        super(app);
        this.path = path;
        LinearLayout page = look.column();
        LinearLayout head = look.row();
        head.setPadding(look.dp(path.isEmpty() ? 20 : 6), look.dp(8), look.dp(6), look.dp(4));
        if (!path.isEmpty()) {
            head.addView(look.icon(R.drawable.back, "Back", look.muted, app::back));
        }
        String name = path.isEmpty() ? "Notes" : path.substring(path.lastIndexOf('/') + 1);
        head.addView(look.title(name, path.isEmpty() ? 27 : 21), Look.size(0, -2, 1));
        cloud = look.icon(R.drawable.cloud, "Syncing", look.muted, () ->
                app.push(new SettingsScreen(app)));
        cloud.setVisibility(View.GONE);
        head.addView(cloud);
        ImageView more = look.icon(R.drawable.more, "More", look.muted, null);
        more.setOnClickListener(this::menu);
        head.addView(more);
        page.addView(head, Look.wide());

        FrameLayout body = new FrameLayout(app);
        ListView list = new ListView(app);
        list.setAdapter(rows);
        list.setDivider(null);
        list.setSelector(android.R.color.transparent);
        list.setClipToPadding(false);
        list.setPadding(look.dp(8), 0, look.dp(8), look.dp(96));
        list.setVerticalScrollBarEnabled(false);
        body.addView(list);
        empty = look.text("", 16, look.muted);
        empty.setGravity(Gravity.CENTER);
        empty.setLineSpacing(look.dp(4), 1);
        empty.setPadding(look.dp(40), 0, look.dp(40), look.dp(60));
        body.addView(empty, new FrameLayout.LayoutParams(-1, -1));
        ImageView plus = look.icon(R.drawable.plus, "New note",
                look.dark ? 0xff1b1a1e : 0xffffffff, () -> app.create(path));
        plus.setBackground(look.touch(look.shape(look.accent, 20), 20));
        plus.setElevation(look.dp(3));
        FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(look.dp(60), look.dp(60),
                Gravity.BOTTOM | Gravity.END);
        p.setMargins(0, 0, look.dp(20), look.dp(18));
        body.addView(plus, p);
        page.addView(body, Look.size(-1, 0, 1));
        view = page;
    }

    @Override
    void shown() {
        app.ask(Core.question("folder", "path", path), a -> {
            items.clear();
            add(FOLDER, a.optJSONArray("folders"));
            add(NOTE, a.optJSONArray("notes"));
            add(FILE, a.optJSONArray("files"));
            empty.setText(items.isEmpty() ? "Nothing here yet.\nThe button below adds a note." : "");
            rows.notifyDataSetChanged();
        });
    }

    private void add(int kind, JSONArray from) {
        for (int i = 0; i < from.length(); i++) {
            items.add(new Item(kind, from.optJSONObject(i)));
        }
    }

    @Override
    void changed() {
        shown();
    }

    @Override
    void status(JSONObject s) {
        String state = s.optString("state");
        cloud.setVisibility(state.isEmpty() || state.equals("off") ? View.GONE : View.VISIBLE);
        cloud.setColorFilter(state.equals("trouble") ? look.red
                : state.equals("busy") ? look.accent : look.muted);
        cloud.setContentDescription("Syncing: " + s.optString("text"));
    }

    private void menu(View at) {
        PopupMenu m = new PopupMenu(app, at);
        m.getMenu().add("New folder").setOnMenuItemClickListener(x -> {
            app.line("New folder", "", "Name", "Add", name ->
                    app.ask(Core.question("make", "path", path.isEmpty() ? name : path + "/" + name),
                            a -> shown()));
            return true;
        });
        m.getMenu().add("Settings").setOnMenuItemClickListener(x -> {
            app.push(new SettingsScreen(app));
            return true;
        });
        m.show();
    }

    private void options(Item item) {
        String path = item.it.optString("path"), name = item.it.optString("name");
        new AlertDialog.Builder(app).setTitle(name).setItems(
                new String[] {"Rename", "Move", "Move to trash"}, (d, i) -> {
                    switch (i) {
                        case 0 -> app.line("Rename", bare(item), "Name", "Rename", text ->
                                app.ask(Core.question("rename", "path", path, "name", text),
                                        a -> shown()));
                        case 1 -> app.move(path, to -> shown());
                        default -> app.trash(path, this::shown);
                    }
                }).show();
    }

    /** The name of a file without its kind, which stays. */
    private static String bare(Item item) {
        String name = item.it.optString("name");
        int dot = name.lastIndexOf('.');
        return item.kind == FILE && dot > 0 ? name.substring(0, dot) : name;
    }

    private void open(Item item) {
        String to = item.it.optString("path");
        switch (item.kind) {
            case FOLDER -> app.push(new FolderScreen(app, to));
            case NOTE -> app.push(new NoteScreen(app, to, -1, false));
            default -> Pictures.open(app, new java.io.File(app.prefs.root(), to));
        }
    }

    /** The time for today, or the day. */
    private String when(long time) {
        int how = DateUtils.isToday(time) ? DateUtils.FORMAT_SHOW_TIME
                : DateUtils.FORMAT_SHOW_DATE | DateUtils.FORMAT_ABBREV_MONTH;
        return DateUtils.formatDateTime(app, time, how);
    }

    private final class Rows extends BaseAdapter {
        @Override
        public int getCount() {
            return items.size();
        }

        @Override
        public Object getItem(int i) {
            return items.get(i);
        }

        @Override
        public long getItemId(int i) {
            return i;
        }

        @Override
        public int getViewTypeCount() {
            return 2;
        }

        @Override
        public int getItemViewType(int i) {
            return items.get(i).kind == NOTE ? 1 : 0;
        }

        @Override
        public View getView(int i, View old, ViewGroup parent) {
            Item item = items.get(i);
            View v = old != null ? old : item.kind == NOTE ? note() : line();
            JSONObject it = item.it;
            if (item.kind == NOTE) {
                ((TextView) v.findViewById(1)).setText(it.optString("name"));
                ((TextView) v.findViewById(2)).setText(when(it.optLong("time")));
                TextView text = v.findViewById(3);
                text.setText(it.optString("text"));
                text.setVisibility(it.optString("text").isEmpty() ? View.GONE : View.VISIBLE);
            } else {
                boolean folder = item.kind == FOLDER;
                ImageView icon = v.findViewById(4);
                icon.setImageResource(folder ? R.drawable.folder : R.drawable.file);
                icon.setImageTintList(ColorStateList.valueOf(folder ? look.accent : look.faint));
                TextView name = v.findViewById(1);
                name.setText(it.optString("name"));
                name.setTextColor(folder ? look.text : look.muted);
                ((TextView) v.findViewById(2)).setText(folder ? it.optString("count") : "");
            }
            v.setOnClickListener(x -> open(item));
            v.setOnLongClickListener(x -> {
                options(item);
                return true;
            });
            return v;
        }

        private View line() {
            LinearLayout v = look.row();
            v.setPadding(look.dp(12), look.dp(13), look.dp(12), look.dp(13));
            v.setBackground(look.touch(null, 14));
            ImageView icon = new ImageView(app);
            icon.setId(4);
            v.addView(icon, Look.size(look.dp(22), look.dp(22), 0));
            TextView name = look.text("", 16, look.text);
            name.setTypeface(Look.medium());
            name.setId(1);
            name.setSingleLine();
            name.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            name.setPadding(look.dp(14), 0, look.dp(8), 0);
            v.addView(name, Look.size(0, -2, 1));
            TextView count = look.text("", 13.5f, look.faint);
            count.setId(2);
            v.addView(count);
            return v;
        }

        private View note() {
            LinearLayout v = look.column();
            v.setPadding(look.dp(12), look.dp(12), look.dp(12), look.dp(12));
            v.setBackground(look.touch(null, 14));
            LinearLayout top = look.row();
            TextView name = look.text("", 16, look.text);
            name.setTypeface(Look.medium());
            name.setId(1);
            name.setSingleLine();
            name.setEllipsize(TextUtils.TruncateAt.END);
            top.addView(name, Look.size(0, -2, 1));
            TextView time = look.text("", 12.5f, look.faint);
            time.setId(2);
            time.setPadding(look.dp(10), 0, 0, 0);
            top.addView(time);
            v.addView(top);
            TextView text = look.text("", 14, look.muted);
            text.setId(3);
            text.setMaxLines(2);
            text.setEllipsize(TextUtils.TruncateAt.END);
            text.setPadding(0, look.dp(3), 0, 0);
            v.addView(text);
            return v;
        }
    }
}
