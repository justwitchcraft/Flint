package app.flint;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.text.Editable;
import android.text.InputType;
import android.text.Layout;
import android.text.Spannable;
import android.text.SpannableStringBuilder;
import android.text.TextWatcher;
import android.view.GestureDetector;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.json.JSONObject;

/**
 * A note that looks finished while it is written. The text is always the source, and only spans
 * make it look different, so every keyboard works the way it does elsewhere.
 */
final class Editor extends EditText {
    /** What the screen around the editor does for it. */
    interface Host {
        /** Somebody changed the text. */
        void typed();

        /** The cursor is somewhere else, or the text before it is different. */
        void moved();

        /** A link was tapped. */
        void follow(int at);

        void show(Bitmap picture);

        /** Looks for a picture and calls {@link #picture} once it is there. */
        void find(String source);
    }

    /** One step to take back. Steps that belong together have the same number. */
    private record Step(int group, int at, String old, String now, int cursor) {}

    /** A line and what makes it look the way it does. */
    private static final class Line {
        int start, end, sum;
        final List<Object> spans = new ArrayList<>();
        final List<int[]> places = new ArrayList<>();
    }

    private final Look look;
    private Host host;
    private List<Line> lines = new ArrayList<>();
    private int[] raw = {};
    private final Map<String, Bitmap> pictures = new HashMap<>();
    private final ArrayDeque<Step> undo = new ArrayDeque<>(), redo = new ArrayDeque<>();
    private int group;
    private long last;
    /** Nothing that happens now was typed. */
    private boolean busy;
    private boolean ready;
    private boolean due;
    private String removed = "";
    private int before;
    private GestureDetector taps;

    Editor(Context context, Look look) {
        super(context);
        this.look = look;
        setBackground(null);
        setTypeface(Look.regular());
        setTextSize(look.size);
        setTextColor(look.text);
        setHintTextColor(look.faint);
        setHighlightColor(Look.mix(look.page, look.accent, 0.4f));
        setLineSpacing(look.dp(5.5f), 1);
        setGravity(android.view.Gravity.TOP);
        setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT);
        setTypeface(Look.regular());
        setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN);
        if (android.os.Build.VERSION.SDK_INT >= 29) {
            android.graphics.drawable.GradientDrawable cursor = look.shape(look.accent, 1);
            cursor.setSize(look.dp(2), 0);
            setTextCursorDrawable(cursor);
        }
        addTextChangedListener(new Typing());
        taps = new GestureDetector(context, new GestureDetector.SimpleOnGestureListener() {
            @Override
            public boolean onSingleTapUp(MotionEvent e) {
                return tapped(e);
            }
        });
        ready = true;
    }

    void host(Host host) {
        this.host = host;
    }

    String source() {
        return getText().toString();
    }

    /** Shows another text, which cannot be taken back. */
    void open(String text) {
        busy = true;
        lines = new ArrayList<>();
        SpannableStringBuilder all = new SpannableStringBuilder(text);
        paint(all, text, -1, -1);
        setText(all, BufferType.EDITABLE);
        busy = false;
        undo.clear();
        redo.clear();
    }

    /** Puts another text there. Only what is different is replaced, so the cursor stays. */
    void replace(String text) {
        String old = source();
        int start = 0, most = Math.min(old.length(), text.length());
        while (start < most && old.charAt(start) == text.charAt(start)) {
            start++;
        }
        int end = 0;
        while (end < most - start
                && old.charAt(old.length() - 1 - end) == text.charAt(text.length() - 1 - end)) {
            end++;
        }
        if (start < old.length() - end || start < text.length() - end) {
            group++;
            put(start, old.length() - end, text.substring(start, text.length() - end));
            repaint();
        }
    }

    private void put(int start, int end, String text) {
        Step step = new Step(group, start, getText().subSequence(start, end).toString(), text,
                getSelectionEnd());
        undo.push(step);
        redo.clear();
        change(start, end, text);
    }

    private void change(int start, int end, String text) {
        busy = true;
        getText().replace(start, end, text);
        busy = false;
    }

    /** Takes back what was done last, or does it again. */
    void back(boolean again) {
        ArrayDeque<Step> from = again ? redo : undo, to = again ? undo : redo;
        if (from.isEmpty()) {
            return;
        }
        int same = from.peek().group, cursor = 0;
        while (!from.isEmpty() && from.peek().group == same) {
            Step s = from.pop();
            String old = again ? s.old : s.now, now = again ? s.now : s.old;
            change(s.at, s.at + old.length(), now);
            cursor = again ? s.at + now.length() : s.cursor;
            to.push(s);
        }
        group++;
        setSelection(Math.max(0, Math.min(cursor, length())));
        repaint();
        host.typed();
    }

    /** Lets Flint change the text, for example to make a word bold. */
    void run(String what) {
        run(what, getSelectionStart(), getSelectionEnd(), false);
    }

    private void run(String what, int from, int to, boolean joined) {
        JSONObject edit = Core.now(Core.question("edit", "what", what, "text", source(),
                "from", Math.max(0, Math.min(from, to)), "to", Math.max(0, Math.max(from, to)),
                "dated", ((Main) getContext()).dated));
        if (!edit.has("start")) {
            return;
        }
        if (!joined) {
            group++;
        }
        put(edit.optInt("start"), edit.optInt("end"), edit.optString("text"));
        if (isFocused()) {
            setSelection(clamp(edit.optInt("from")), clamp(edit.optInt("to")));
        }
        if (!joined) {
            group++;
            repaint();
            host.typed();
        }
    }

    private int clamp(int at) {
        return Math.max(0, Math.min(at, length()));
    }

    /** Writes something where the cursor is. */
    void insert(int start, int end, String text) {
        group++;
        put(start, end, text);
        setSelection(clamp(start + text.length()));
        group++;
        repaint();
        host.typed();
    }

    /** Follows the keyboard: remembers every step, and goes on with lists. */
    private final class Typing implements TextWatcher {
        @Override
        public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            if (!busy && ready) {
                removed = s.subSequence(start, start + count).toString();
                before = getSelectionEnd();
            }
        }

        private int at;
        private String added = "";

        @Override
        public void onTextChanged(CharSequence s, int start, int old, int count) {
            if (!busy && ready) {
                at = start;
                added = s.subSequence(start, start + count).toString();
            }
        }

        @Override
        public void afterTextChanged(Editable s) {
            if (busy || !ready) {
                return;
            }
            // Keyboards like to replace a whole word to change its end.
            int same = 0;
            while (same < Math.min(removed.length(), added.length())
                    && removed.charAt(same) == added.charAt(same)) {
                same++;
            }
            String old = removed.substring(same), now = added.substring(same);
            int start = at + same;
            if (old.isEmpty() && now.isEmpty()) {
                return;
            }
            long time = System.currentTimeMillis();
            boolean word = now.length() == 1 && !Character.isWhitespace(now.charAt(0));
            if (time - last > 1200 || !word && !old.isEmpty() != undoing()) {
                group++;
            }
            last = time;
            undo.push(new Step(group, start, old, now, before));
            redo.clear();
            if (now.equals("\n") && old.isEmpty()) {
                run("enter", start + 1, start + 1, true);
                group++;
            } else if (old.equals(" ") && now.isEmpty()) {
                run("erase", start, start, true);
            }
            repaint();
            host.typed();
        }

        /** Whether the last step only removed something. */
        private boolean undoing() {
            return !undo.isEmpty() && undo.peek().now.isEmpty();
        }
    }

    @Override
    protected void onSelectionChanged(int start, int end) {
        super.onSelectionChanged(start, end);
        if (ready && host != null && !busy && !due) {
            due = true;
            post(() -> {
                due = false;
                repaint();
                host.moved();
            });
        }
    }

    @Override
    protected void onFocusChanged(boolean focused, int direction, Rect from) {
        super.onFocusChanged(focused, direction, from);
        if (ready && host != null) {
            repaint();
            host.moved();
        }
    }

    // Looks

    void picture(String source, Bitmap picture) {
        pictures.put(source, picture);
        lines.forEach(l -> l.sum = 0);
        repaint();
    }

    void repaint() {
        boolean here = isFocused();
        beginBatchEdit();
        paint(getText(), source(), here ? getSelectionStart() : -1, here ? getSelectionEnd() : -1);
        endBatchEdit();
    }

    private void paint(Spannable all, String text, int from, int to) {
        int[] now = Core.looks(text, from, to);
        List<Line> next = new ArrayList<>();
        List<Integer> places = new ArrayList<>();
        for (int i = 0; i < now.length; i += 6 + now[i + 5] * 3) {
            Line l = new Line();
            l.start = now[i];
            l.end = now[i + 1];
            int sum = 17 + l.end - l.start;
            for (int k = i + 2; k < i + 6 + now[i + 5] * 3; k++) {
                boolean place = k >= i + 6 && (k - i) % 3 != 2;
                sum = sum * 31 + (place ? now[k] - l.start : now[k]);
            }
            l.sum = sum == 0 ? 1 : sum;
            next.add(l);
            places.add(i);
        }
        // Most lines are what they were, and only moved.
        int top = 0, most = Math.min(lines.size(), next.size());
        while (top < most && same(all, lines.get(top), next.get(top))) {
            next.set(top, moved(lines.get(top), next.get(top)));
            top++;
        }
        int foot = 0;
        while (foot < most - top) {
            int a = lines.size() - 1 - foot, b = next.size() - 1 - foot;
            if (!same(all, lines.get(a), next.get(b))) {
                break;
            }
            next.set(b, moved(lines.get(a), next.get(b)));
            foot++;
        }
        for (Line l : lines.subList(top, lines.size() - foot)) {
            l.spans.forEach(all::removeSpan);
        }
        for (int i = top; i < next.size() - foot; i++) {
            dress(all, text, next.get(i), now, places.get(i));
        }
        lines = next;
        raw = now;
    }

    private static boolean same(Spannable all, Line old, Line now) {
        if (old.sum != now.sum) {
            return false;
        }
        for (int i = 0; i < old.spans.size(); i++) {
            Object span = old.spans.get(i);
            int[] place = old.places.get(i);
            if (all.getSpanStart(span) != now.start + place[0]
                    || all.getSpanEnd(span) != now.start + place[1]) {
                return false;
            }
        }
        return true;
    }

    private static Line moved(Line old, Line now) {
        old.start = now.start;
        old.end = now.end;
        return old;
    }

    private void span(Spannable all, Line l, Object span, int start, int end) {
        if (start < end) {
            all.setSpan(span, start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE);
            l.spans.add(span);
            l.places.add(new int[] {start - l.start, end - l.start});
        }
    }

    private void dress(Spannable all, String text, Line l, int[] now, int i) {
        int kind = now[i + 2], depth = now[i + 3], quotes = now[i + 4], count = now[i + 5];
        float em = getTextSize();
        boolean item = kind >= 10 && kind <= 12;
        float sign = 0;
        if (item) {
            sign = em * 1.55f;
            // Numbers can be of any length, and rows below them begin where their text does.
            for (int k = i + 6; k < i + 6 + count * 3; k += 3) {
                if (now[k + 2] == Spans.FAINT && kind == 10 && now[k] < now[k + 1]) {
                    sign = getPaint().measureText(text, now[k], now[k + 1]) + gap();
                    break;
                }
                if ((now[k + 2] & (Spans.HIDDEN | Spans.FAINT)) == 0) {
                    break;
                }
            }
        }
        if (depth > 0 || quotes > 0) {
            int left = Math.round(Math.max(0, depth - 1) * em * 1.5f);
            int hang = item ? Math.round(sign) : depth > 0 ? Math.round(em * 1.55f) : 0;
            span(all, l, new Spans.Margin(left + (item ? 0 : hang), left + hang, quotes,
                    Math.round(em * 0.95f), look.accent), l.start, l.end);
        }
        if (kind >= 1 && kind <= 6) {
            float[] scale = {1.55f, 1.32f, 1.17f, 1.08f, 1.03f, 1};
            span(all, l, new Spans.Size(scale[kind - 1], true), l.start, l.end);
        } else if (kind == 20 || kind == 21) {
            span(all, l, new Spans.Block(look.inset), l.start, l.end);
            span(all, l, new Spans.Mono(0.87f), l.start, l.end);
        } else if (kind >= 50 && kind <= 52) {
            span(all, l, new Spans.Mono(0.82f), l.start, l.end);
        } else if (kind == 30 || kind == 31 || kind == 60) {
            span(all, l, new Spans.Mark(kind == 30 ? look.muted : look.faint, 0), l.start, l.end);
            span(all, l, new Spans.Size(0.87f, false), l.start, l.end);
        } else if (kind == 70) {
            span(all, l, new Spans.Size(1, true), l.start, l.end);
        } else if (kind == 40) {
            boolean here = isFocused() && getSelectionEnd() >= l.start
                    && getSelectionStart() <= l.end;
            span(all, l, here ? new Spans.Mark(look.faint, 0) : new Spans.Rule(look.line, this),
                    l.start, l.end);
        }
        for (int k = i + 6; k < i + 6 + count * 3; k += 3) {
            int start = now[k], end = now[k + 1], style = now[k + 2];
            if ((style & Spans.HIDDEN) != 0) {
                span(all, l, new Spans.Hide(), start, end);
            } else if ((style & Spans.BULLET) != 0) {
                span(all, l, new Spans.Bullet(look.accent, em * 0.17f, sign - gap()), start, end);
            } else if ((style & (Spans.OPEN | Spans.DONE)) != 0) {
                span(all, l, new Spans.Box((style & Spans.DONE) != 0, em, sign - gap(), look),
                        start, end);
                if (kind == 12) {
                    span(all, l, new Spans.Mark(look.muted, Spans.STRIKE), end + 1, l.end);
                }
            } else if ((style & Spans.IMAGE) != 0) {
                String source = text.substring(start, end);
                Bitmap picture = pictures.get(source);
                if (picture != null) {
                    span(all, l, new Spans.Picture(picture, this, look.dp(8)), start, end);
                } else {
                    span(all, l, new Spans.Mark(look.faint, 0), start, end);
                    if (host != null && !pictures.containsKey(source)) {
                        // It is only looked for once, also if there is none.
                        pictures.put(source, null);
                        host.find(source);
                    }
                }
            } else {
                mark(all, l, start, end, style);
            }
        }
    }

    private float gap() {
        return getPaint().measureText(" ");
    }

    private void mark(Spannable all, Line l, int start, int end, int style) {
        int color = 0;
        if ((style & (Spans.LINK | Spans.TAG)) != 0) {
            color = look.accent;
        } else if ((style & Spans.LATE) != 0) {
            color = look.red;
        } else if ((style & Spans.SOON) != 0) {
            color = look.amber;
        } else if ((style & Spans.DATE) != 0) {
            color = look.muted;
        } else if ((style & Spans.FAINT) != 0) {
            color = look.faint;
        }
        if ((style & (Spans.CODE | Spans.KEY | Spans.MATH)) != 0) {
            span(all, l, new Spans.Mono(0.9f), start, end);
        }
        Spans.Mark mark = new Spans.Mark(color, style);
        mark.back = (style & Spans.MARK) != 0 ? look.mark
                : (style & (Spans.CODE | Spans.KEY)) != 0 ? look.inset : 0;
        span(all, l, mark, start, end);
    }

    // Touch

    @Override
    public boolean onTouchEvent(MotionEvent e) {
        if (taps != null && taps.onTouchEvent(e)) {
            // This was not meant for the cursor.
            MotionEvent end = MotionEvent.obtain(e);
            end.setAction(MotionEvent.ACTION_CANCEL);
            super.onTouchEvent(end);
            end.recycle();
            return true;
        }
        return super.onTouchEvent(e);
    }

    private boolean tapped(MotionEvent e) {
        Layout layout = getLayout();
        if (layout == null || host == null) {
            return false;
        }
        float x = e.getX() - getTotalPaddingLeft() + getScrollX();
        int y = Math.round(e.getY()) - getTotalPaddingTop() + getScrollY();
        int row = layout.getLineForVertical(y);
        int at = layout.getOffsetForHorizontal(row, x);
        if (y < 0 || y > layout.getHeight()) {
            return false;
        }
        for (int i = 0; i < raw.length; i += 6 + raw[i + 5] * 3) {
            if (at < raw[i] || at > raw[i + 1]) {
                continue;
            }
            for (int k = i + 6; k < i + 6 + raw[i + 5] * 3; k += 3) {
                int start = raw[k], end = raw[k + 1], style = raw[k + 2];
                if ((style & (Spans.OPEN | Spans.DONE)) != 0) {
                    // Fingers are wider than boxes.
                    if (layout.getLineForOffset(start) == row
                            && x < layout.getPrimaryHorizontal(end) + look.dp(4)) {
                        run("tick", raw[i], raw[i], false);
                        return true;
                    }
                } else if (at < start || at > end || x > layout.getLineRight(row)) {
                    continue;
                } else if ((style & Spans.IMAGE) != 0) {
                    Bitmap picture = pictures.get(source().substring(start, end));
                    if (picture != null) {
                        host.show(picture);
                        return true;
                    }
                } else if ((style & (Spans.LINK | Spans.TAG)) != 0 && !near(start, end)) {
                    host.follow(Math.min(at, end - 1));
                    return true;
                }
            }
        }
        return false;
    }

    /** Whether the cursor is in or right next to something, so that it is being written. */
    private boolean near(int start, int end) {
        return isFocused() && getSelectionEnd() >= start - 2 && getSelectionStart() <= end + 2;
    }

    // Keys and the clipboard

    @Override
    public boolean onTextContextMenuItem(int id) {
        switch (id) {
            case android.R.id.paste:
                id = android.R.id.pasteAsPlainText;
                break;
            case android.R.id.undo:
                back(false);
                return true;
            case android.R.id.redo:
                back(true);
                return true;
            default:
        }
        return super.onTextContextMenuItem(id);
    }

    @Override
    public boolean onKeyDown(int code, KeyEvent e) {
        if (code == KeyEvent.KEYCODE_TAB) {
            run(e.isShiftPressed() ? "higher" : "deeper");
            return true;
        }
        if (e.isCtrlPressed()) {
            switch (code) {
                case KeyEvent.KEYCODE_Z -> back(e.isShiftPressed());
                case KeyEvent.KEYCODE_Y -> back(true);
                case KeyEvent.KEYCODE_B -> run("bold");
                case KeyEvent.KEYCODE_I -> run("italic");
                case KeyEvent.KEYCODE_ENTER -> run("tick");
                default -> {
                    return super.onKeyDown(code, e);
                }
            }
            return true;
        }
        return super.onKeyDown(code, e);
    }
}
