package app.flint;

import android.app.DatePickerDialog;
import android.graphics.Canvas;
import android.graphics.RectF;
import android.view.Gravity;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.time.LocalDate;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The tasks of all notes in one list, by the day they are due. */
final class TaskScreen extends Screen {
    private final LinearLayout list;
    private final EditText field;
    private final TextView other;
    private boolean done;

    TaskScreen(Main app) {
        super(app);
        LinearLayout page = look.column();
        LinearLayout head = look.row();
        head.setPadding(look.dp(20), look.dp(8), look.dp(8), look.dp(6));
        head.addView(look.title("Tasks", 27), Look.size(0, look.dp(48), 1));
        ((TextView) head.getChildAt(0)).setGravity(Gravity.CENTER_VERTICAL);
        other = look.text("Done", 14.5f, look.muted);
        other.setTypeface(Look.medium());
        other.setGravity(Gravity.CENTER);
        other.setMinHeight(look.dp(40));
        other.setPadding(look.dp(14), 0, look.dp(14), 0);
        other.setOnClickListener(x -> {
            done = !done;
            other.setTextColor(done ? look.accent : look.muted);
            other.setBackground(done ? look.shape(look.soft, 14) : null);
            shown();
        });
        head.addView(other);
        page.addView(head, Look.wide());

        field = look.field("Add a task, such as Call Ann @friday");
        field.setImeOptions(EditorInfo.IME_ACTION_DONE);
        field.setOnEditorActionListener((v, action, e) -> {
            // Real keys are told when they go down and when they come up.
            boolean up = e != null && e.getAction() == android.view.KeyEvent.ACTION_UP;
            String text = field.getText().toString();
            if (!up && !text.isBlank()) {
                field.setText("");
                app.askAlways(Core.question("task", "text", text), a -> {
                    if (a.has("error") && field.length() == 0) {
                        field.setText(text);
                    }
                    shown();
                });
            }
            return true;
        });
        LinearLayout.LayoutParams p = Look.size(-1, look.dp(48), 0);
        p.setMargins(look.dp(16), 0, look.dp(16), 0);
        page.addView(field, p);

        ScrollView scroll = new ScrollView(app);
        scroll.setVerticalScrollBarEnabled(false);
        list = look.column();
        list.setPadding(look.dp(8), 0, look.dp(8), look.dp(24));
        scroll.addView(list);
        page.addView(scroll, Look.size(-1, 0, 1));
        view = page;
    }

    @Override
    void changed() {
        shown();
    }

    @Override
    void shown() {
        app.ask(Core.question("tasks", "done", done), a -> {
            list.removeAllViews();
            JSONArray groups = a.optJSONArray("groups");
            for (int i = 0; i < groups.length(); i++) {
                JSONObject g = groups.optJSONObject(i);
                TextView title = look.heading(g.optString("title"));
                title.setTextColor(g.optBoolean("late") ? look.red : look.muted);
                title.setPadding(look.dp(12), look.dp(20), look.dp(12), look.dp(4));
                list.addView(title);
                JSONArray tasks = g.optJSONArray("tasks");
                for (int k = 0; k < tasks.length(); k++) {
                    list.addView(row(tasks.optJSONObject(k)), Look.wide());
                }
            }
            if (groups.length() == 0) {
                TextView none = look.text(done ? "Nothing is done yet." : "Nothing to do.", 16,
                        look.muted);
                none.setGravity(Gravity.CENTER);
                none.setPadding(0, look.dp(120), 0, 0);
                list.addView(none, Look.wide());
            }
        });
    }

    private View row(JSONObject t) {
        LinearLayout v = look.row();
        v.setBackground(look.touch(null, 14));
        v.setGravity(Gravity.TOP);
        Box box = new Box(t.optBoolean("done"));
        box.setOnClickListener(x -> {
            box.on = !box.on;
            box.invalidate();
            Core.ask(with(t, "tick", "done", box.on), a -> {
                String say = Core.text(a, a.has("error") ? "error" : "say");
                if (say != null) {
                    app.say(say);
                }
                // The tick can be seen for a moment before the task leaves.
                box.postDelayed(this::shown, 350);
            });
        });
        v.addView(box, Look.size(look.dp(46), look.dp(46), 0));
        LinearLayout words = look.column();
        words.setPadding(0, look.dp(12), look.dp(8), look.dp(11));
        words.addView(look.text(t.optString("text"), 16, done ? look.muted : look.text));
        String day = Core.text(t, "day"), repeats = Core.text(t, "repeats");
        String under = t.optString("note") + (repeats == null ? "" : "  \u00b7  " + repeats);
        TextView note = look.text(under, 13, look.faint);
        note.setPadding(0, look.dp(3), 0, 0);
        words.addView(note);
        v.addView(words, Look.size(0, -2, 1));
        if (!done) {
            TextView due = look.text(day == null ? "" : day, 13.5f,
                    t.optBoolean("late") ? look.red : look.muted);
            due.setGravity(Gravity.CENTER);
            due.setMinWidth(look.dp(48));
            due.setMinHeight(look.dp(46));
            due.setPadding(look.dp(8), 0, look.dp(10), 0);
            due.setContentDescription(day == null ? "Set a day" : "Due " + day);
            if (day == null) {
                android.graphics.drawable.Drawable icon = app.getDrawable(R.drawable.today);
                icon.setTint(look.faint);
                icon.setBounds(0, 0, look.dp(20), look.dp(20));
                due.setCompoundDrawables(null, null, icon, null);
            }
            due.setOnClickListener(x -> date(t));
            v.addView(due);
        }
        v.setOnClickListener(x ->
                app.push(new NoteScreen(app, t.optString("path"), t.optInt("at"), false)));
        return v;
    }

    /** The question about a task, with everything that is needed to find it again. */
    private static JSONObject with(JSONObject t, String what, String key, Object value) {
        try {
            return Core.question(what, "path", t.get("path"), "start", t.get("start"),
                    "line", t.get("line"), key, value);
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    private void date(JSONObject t) {
        String old = Core.text(t, "due");
        LocalDate day = old == null ? LocalDate.now() : LocalDate.parse(old);
        DatePickerDialog d = new DatePickerDialog(app, (x, year, month, date) ->
                app.ask(with(t, "due", "day", LocalDate.of(year, month + 1, date).toString()),
                        a -> shown()),
                day.getYear(), day.getMonthValue() - 1, day.getDayOfMonth());
        if (old != null) {
            d.setButton(DatePickerDialog.BUTTON_NEUTRAL, "No date", (x, w) ->
                    app.ask(with(t, "due", "day", ""), a -> shown()));
        }
        d.show();
    }

    private final class Box extends View {
        boolean on;

        Box(boolean on) {
            super(app);
            this.on = on;
            setContentDescription(on ? "Done" : "Not done");
            setBackground(look.touch(null, 24));
        }

        @Override
        protected void onDraw(Canvas c) {
            float side = look.dp(20), x = (getWidth() - side) / 2, y = look.dp(13);
            Spans.Box.draw(c, new RectF(x, y, x + side, y + side), on, look);
        }
    }
}
