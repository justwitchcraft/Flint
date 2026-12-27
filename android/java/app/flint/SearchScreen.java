package app.flint;

import android.text.Editable;
import android.text.InputType;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.text.style.BackgroundColorSpan;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import org.json.JSONArray;
import org.json.JSONObject;

/** Finds notes by their names and texts, or shows which ones have links to another one. */
final class SearchScreen extends Screen {
    private final EditText field;
    private final LinearLayout results;
    private final boolean main;
    private final String linked;
    private final Runnable again = this::search;
    private boolean before;

    SearchScreen(Main app, String text) {
        this(app, text, null);
    }

    /** With a path in `linked`, there is nothing to type. */
    SearchScreen(Main app, String text, String linked) {
        super(app);
        this.linked = linked;
        main = linked == null && text.isEmpty();
        LinearLayout page = look.column();
        LinearLayout head = look.row();
        head.setPadding(look.dp(main ? 16 : 6), look.dp(10), look.dp(16), look.dp(8));
        if (!main) {
            head.addView(look.icon(R.drawable.back, "Back", look.muted, app::back));
        }
        field = look.field("Search all notes");
        if (linked == null) {
            field.setInputType(InputType.TYPE_CLASS_TEXT);
            field.setTypeface(Look.regular());
            field.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
            field.setText(text);
            field.setSelection(text.length());
            field.addTextChangedListener(new TextWatcher() {
                @Override
                public void beforeTextChanged(CharSequence s, int start, int count, int after) {}

                @Override
                public void onTextChanged(CharSequence s, int start, int old, int count) {}

                @Override
                public void afterTextChanged(Editable s) {
                    field.removeCallbacks(again);
                    field.postDelayed(again, 120);
                }
            });
            field.setOnEditorActionListener((v, action, e) -> {
                app.keyboard(null);
                return true;
            });
            head.addView(field, Look.size(0, look.dp(48), 1));
        } else {
            head.addView(look.title("Links to this note", 20), Look.size(0, -2, 1));
        }
        page.addView(head, Look.wide());
        ScrollView scroll = new ScrollView(app);
        scroll.setVerticalScrollBarEnabled(false);
        results = look.column();
        results.setPadding(look.dp(8), 0, look.dp(8), look.dp(24));
        scroll.addView(results);
        page.addView(scroll, Look.size(-1, 0, 1));
        view = page;
    }

    @Override
    boolean bar() {
        return main;
    }

    @Override
    void shown() {
        search();
        if (main && !before && field.length() == 0) {
            app.keyboard(field);
        }
        before = true;
    }

    @Override
    void changed() {
        search();
    }

    private void search() {
        String text = field.getText().toString();
        if (linked != null) {
            app.ask(Core.question("backlinks", "path", linked), a -> list(a, "No note leads here."));
        } else if (text.isBlank()) {
            app.ask(Core.question("tags"), a -> tags(a.optJSONArray("tags")));
        } else {
            Core.ask(Core.question("search", "text", text), a -> {
                if (!text.equals(field.getText().toString())) {
                    return;
                }
                // Half of a search often makes no sense yet.
                String wrong = Core.text(a, "error");
                if (wrong != null) {
                    results.removeAllViews();
                    results.addView(look.heading(wrong));
                } else {
                    list(a, "Nothing found.");
                }
            });
        }
    }

    private void tags(JSONArray all) {
        results.removeAllViews();
        if (all.length() == 0) {
            return;
        }
        results.addView(look.heading("Tags"));
        Wrap wrap = new Wrap(app, look.dp(8));
        wrap.setPadding(look.dp(12), 0, look.dp(12), 0);
        for (int i = 0; i < Math.min(80, all.length()); i++) {
            String tag = all.optJSONArray(i).optString(0).replaceFirst("^#", "");
            TextView v = look.text("#" + tag, 14.5f, look.accent);
            v.setPadding(look.dp(13), look.dp(8), look.dp(13), look.dp(8));
            v.setBackground(look.touch(look.shape(look.soft, 12), 12));
            v.setOnClickListener(x -> {
                field.setText("tag:" + tag + " ");
                field.setSelection(field.length());
                app.keyboard(null);
            });
            wrap.addView(v);
        }
        results.addView(wrap);
    }

    private void list(JSONObject a, String none) {
        results.removeAllViews();
        JSONArray notes = a.optJSONArray("notes");
        if (notes.length() == 0) {
            results.addView(look.heading(none));
        }
        for (int i = 0; i < notes.length(); i++) {
            JSONObject note = notes.optJSONObject(i);
            JSONArray lines = note.optJSONArray("lines");
            LinearLayout v = look.column();
            v.setPadding(look.dp(12), look.dp(11), look.dp(12), look.dp(11));
            v.setBackground(look.touch(null, 14));
            LinearLayout top = look.row();
            TextView name = look.text(note.optString("name"), 16, look.text);
            name.setTypeface(Look.medium());
            name.setSingleLine();
            name.setEllipsize(TextUtils.TruncateAt.END);
            top.addView(name, Look.size(0, -2, 1));
            TextView folder = look.text(note.optString("folder"), 12.5f, look.faint);
            folder.setSingleLine();
            folder.setMaxWidth(look.dp(130));
            folder.setEllipsize(TextUtils.TruncateAt.START);
            folder.setPadding(look.dp(10), 0, 0, 0);
            top.addView(folder);
            v.addView(top, Look.wide());
            for (int k = 0; k < lines.length(); k++) {
                JSONObject line = lines.optJSONObject(k);
                TextView t = look.text(marked(line), 14, look.muted);
                t.setMaxLines(2);
                t.setEllipsize(TextUtils.TruncateAt.END);
                t.setPadding(0, look.dp(4), 0, 0);
                t.setOnClickListener(x -> open(note, line.optInt("at")));
                v.addView(t, Look.wide());
            }
            v.setOnClickListener(x -> open(note, -1));
            results.addView(v, Look.wide());
        }
        if (a.optBoolean("more")) {
            results.addView(look.heading("There are more. Another word helps."));
        }
    }

    private void open(JSONObject note, int at) {
        app.push(new NoteScreen(app, note.optString("path"), at, false));
    }

    private CharSequence marked(JSONObject line) {
        String text = line.optString("text");
        SpannableString s = new SpannableString(text);
        JSONArray marks = line.optJSONArray("marks");
        for (int i = 0; i < marks.length(); i++) {
            int from = marks.optJSONArray(i).optInt(0), to = marks.optJSONArray(i).optInt(1);
            if (from < to && to <= text.length()) {
                s.setSpan(new BackgroundColorSpan(look.mark), from, to,
                        Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
        }
        return s;
    }

    /** Puts things next to each other, and into a new row when one is full. */
    private static final class Wrap extends ViewGroup {
        private final int gap;

        Wrap(Main app, int gap) {
            super(app);
            this.gap = gap;
        }

        private int place(int width, boolean really) {
            int x = getPaddingLeft(), y = 0, high = 0;
            for (int i = 0; i < getChildCount(); i++) {
                View v = getChildAt(i);
                int w = v.getMeasuredWidth(), h = v.getMeasuredHeight();
                if (x + w > width - getPaddingRight() && x > getPaddingLeft()) {
                    x = getPaddingLeft();
                    y += high + gap;
                    high = 0;
                }
                if (really) {
                    v.layout(x, y, x + w, y + h);
                }
                x += w + gap;
                high = Math.max(high, h);
            }
            return y + high;
        }

        @Override
        protected void onMeasure(int wide, int high) {
            int width = MeasureSpec.getSize(wide);
            measureChildren(MeasureSpec.makeMeasureSpec(width, MeasureSpec.AT_MOST),
                    MeasureSpec.UNSPECIFIED);
            setMeasuredDimension(width, place(width, false));
        }

        @Override
        protected void onLayout(boolean changed, int l, int t, int r, int b) {
            place(r - l, true);
        }
    }
}
