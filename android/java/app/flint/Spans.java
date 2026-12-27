package app.flint;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Typeface;
import android.text.Layout;
import android.text.TextPaint;
import android.text.style.LeadingMarginSpan;
import android.text.style.LineBackgroundSpan;
import android.text.style.MetricAffectingSpan;
import android.text.style.ReplacementSpan;
import android.text.style.UpdateLayout;
import android.widget.TextView;

/** What makes parts of a note look different from its source. */
final class Spans {
    // The same numbers as in src/edit/shown.rs and android/core/src/look.rs.
    static final int BOLD = 1, ITALIC = 1 << 1, STRIKE = 1 << 2, UNDERLINE = 1 << 3;
    static final int CODE = 1 << 4, MARK = 1 << 5, MATH = 1 << 6, LINK = 1 << 7, TAG = 1 << 8;
    static final int SUB = 1 << 9, SUP = 1 << 10, KEY = 1 << 11, FAINT = 1 << 12;
    static final int DATE = 1 << 14, LATE = 1 << 15, SOON = 1 << 16;
    static final int HIDDEN = 1 << 20, IMAGE = 1 << 21, BULLET = 1 << 22;
    static final int OPEN = 1 << 23, DONE = 1 << 24;

    private Spans() {}

    /** Colors, weights and lines. */
    static final class Mark extends MetricAffectingSpan {
        private final int color, style;
        int back;

        Mark(int color, int style) {
            this.color = color;
            this.style = style;
        }

        @Override
        public void updateDrawState(TextPaint p) {
            updateMeasureState(p);
            if (color != 0) {
                p.setColor(color);
            }
            if (back != 0) {
                p.bgColor = back;
            }
            if ((style & STRIKE) != 0) {
                p.setStrikeThruText(true);
            }
            if ((style & UNDERLINE) != 0) {
                p.setUnderlineText(true);
            }
        }

        @Override
        public void updateMeasureState(TextPaint p) {
            if ((style & (BOLD | ITALIC)) != 0) {
                p.setTypeface(Look.with(p.getTypeface(), (style & BOLD) != 0,
                        (style & ITALIC) != 0));
            }
            if ((style & (SUB | SUP)) != 0) {
                p.baselineShift += Math.round(p.ascent() * ((style & SUP) != 0 ? 0.35f : -0.15f));
                p.setTextSize(p.getTextSize() * 0.75f);
            }
        }
    }

    static final class Size extends MetricAffectingSpan {
        private final float scale;
        private final boolean bold;

        Size(float scale, boolean bold) {
            this.scale = scale;
            this.bold = bold;
        }

        @Override
        public void updateDrawState(TextPaint p) {
            updateMeasureState(p);
        }

        @Override
        public void updateMeasureState(TextPaint p) {
            p.setTextSize(p.getTextSize() * scale);
            if (bold) {
                p.setTypeface(Look.with(p.getTypeface(), true, false));
            }
        }
    }

    static final class Mono extends MetricAffectingSpan {
        private final float scale;

        Mono(float scale) {
            this.scale = scale;
        }

        @Override
        public void updateDrawState(TextPaint p) {
            updateMeasureState(p);
        }

        @Override
        public void updateMeasureState(TextPaint p) {
            p.setTypeface(Typeface.MONOSPACE);
            p.setTextSize(p.getTextSize() * scale);
        }
    }

    /** Takes no place at all. */
    static final class Hide extends ReplacementSpan {
        @Override
        public int getSize(Paint p, CharSequence s, int start, int end, Paint.FontMetricsInt fm) {
            if (fm != null) {
                p.getFontMetricsInt(fm);
            }
            return 0;
        }

        @Override
        public void draw(Canvas c, CharSequence s, int start, int end, float x, int top, int y,
                int bottom, Paint p) {}
    }

    /** Something drawn in place of the sign of a line. */
    private abstract static class Sign extends ReplacementSpan {
        private final float width;

        Sign(float width) {
            this.width = width;
        }

        @Override
        public int getSize(Paint p, CharSequence s, int start, int end, Paint.FontMetricsInt fm) {
            if (fm != null) {
                p.getFontMetricsInt(fm);
            }
            return Math.round(width);
        }
    }

    static final class Bullet extends Sign {
        private final int color;
        private final float radius;

        Bullet(int color, float radius, float width) {
            super(width);
            this.color = color;
            this.radius = radius;
        }

        @Override
        public void draw(Canvas c, CharSequence s, int start, int end, float x, int top, int y,
                int bottom, Paint p) {
            Paint dot = new Paint(Paint.ANTI_ALIAS_FLAG);
            dot.setColor(color);
            c.drawCircle(x + radius * 3, y + p.ascent() * 0.36f, radius, dot);
        }
    }

    static final class Box extends Sign {
        private final boolean done;
        private final float em;
        private final Look look;

        Box(boolean done, float em, float width, Look look) {
            super(width);
            this.done = done;
            this.em = em;
            this.look = look;
        }

        @Override
        public void draw(Canvas c, CharSequence s, int start, int end, float x, int top, int y,
                int bottom, Paint p) {
            float side = em * 1.08f, middle = y - em * 0.36f;
            draw(c, new RectF(x + 1, middle - side / 2, x + 1 + side, middle + side / 2), done, look);
        }

        static void draw(Canvas c, RectF r, boolean done, Look look) {
            float side = r.width();
            Paint pen = new Paint(Paint.ANTI_ALIAS_FLAG);
            pen.setStrokeWidth(side * 0.09f);
            pen.setStyle(done ? Paint.Style.FILL_AND_STROKE : Paint.Style.STROKE);
            pen.setColor(done ? look.accent : look.faint);
            r.inset(side * 0.05f, side * 0.05f);
            c.drawRoundRect(r, side * 0.24f, side * 0.24f, pen);
            if (done) {
                pen.setStyle(Paint.Style.STROKE);
                pen.setStrokeWidth(side * 0.12f);
                pen.setStrokeCap(Paint.Cap.ROUND);
                pen.setColor(look.page);
                float w = r.width();
                c.drawLines(new float[] {
                    r.left + w * 0.25f, r.top + w * 0.52f, r.left + w * 0.43f, r.top + w * 0.7f,
                    r.left + w * 0.43f, r.top + w * 0.7f, r.left + w * 0.76f, r.top + w * 0.32f,
                }, pen);
            }
        }
    }

    /** A line across the note. */
    static final class Rule extends ReplacementSpan {
        private final int color;
        private final TextView view;

        Rule(int color, TextView view) {
            this.color = color;
            this.view = view;
        }

        private int width() {
            return Math.max(1, view.getWidth() - view.getTotalPaddingLeft()
                    - view.getTotalPaddingRight() - 1);
        }

        @Override
        public int getSize(Paint p, CharSequence s, int start, int end, Paint.FontMetricsInt fm) {
            if (fm != null) {
                p.getFontMetricsInt(fm);
            }
            return 1;
        }

        @Override
        public void draw(Canvas c, CharSequence s, int start, int end, float x, int top, int y,
                int bottom, Paint p) {
            Paint pen = new Paint();
            pen.setColor(color);
            pen.setStrokeWidth(Math.max(2, p.getTextSize() * 0.06f));
            float middle = y + p.ascent() * 0.36f;
            c.drawLine(x, middle, x + width(), middle, pen);
        }
    }

    static final class Picture extends ReplacementSpan {
        private final Bitmap picture;
        private final TextView view;
        private final int gap;

        Picture(Bitmap picture, TextView view, int gap) {
            this.picture = picture;
            this.view = view;
            this.gap = gap;
        }

        private int width() {
            int room = view.getWidth() - view.getTotalPaddingLeft() - view.getTotalPaddingRight();
            // Before the first layout, the screen is the best guess.
            room = room > 0 ? room : view.getResources().getDisplayMetrics().widthPixels * 7 / 8;
            return Math.min(room - 1, picture.getWidth());
        }

        private int height() {
            return Math.round(width() * (float) picture.getHeight() / picture.getWidth());
        }

        @Override
        public int getSize(Paint p, CharSequence s, int start, int end, Paint.FontMetricsInt fm) {
            if (fm != null) {
                fm.ascent = fm.top = -height() - gap;
                fm.descent = fm.bottom = gap;
            }
            return width();
        }

        @Override
        public void draw(Canvas c, CharSequence s, int start, int end, float x, int top, int y,
                int bottom, Paint p) {
            RectF to = new RectF(x, y - height(), x + width(), y);
            c.drawBitmap(picture, null, to, new Paint(Paint.FILTER_BITMAP_FLAG));
        }
    }

    /** Moves lists in, and draws a bar next to quotes. */
    static final class Margin implements LeadingMarginSpan, UpdateLayout {
        private final int first, rest, quotes, step, color;

        Margin(int first, int rest, int quotes, int step, int color) {
            this.first = first;
            this.rest = rest;
            this.quotes = quotes;
            this.step = step;
            this.color = color;
        }

        @Override
        public int getLeadingMargin(boolean isFirst) {
            return quotes * step + (isFirst ? first : rest);
        }

        @Override
        public void drawLeadingMargin(Canvas c, Paint p, int x, int dir, int top, int baseline,
                int bottom, CharSequence text, int start, int end, boolean isFirst, Layout l) {
            int old = p.getColor();
            p.setColor((color & 0xffffff) | 0x99000000);
            for (int i = 0; i < quotes; i++) {
                float left = x + i * step * dir, width = step * 0.16f;
                c.drawRect(Math.min(left, left + width * dir), top,
                        Math.max(left, left + width * dir), bottom, p);
            }
            p.setColor(old);
        }
    }

    /** The background of code. */
    static final class Block implements LineBackgroundSpan {
        private final int color;

        Block(int color) {
            this.color = color;
        }

        @Override
        public void drawBackground(Canvas c, Paint p, int left, int right, int top, int baseline,
                int bottom, CharSequence text, int start, int end, int number) {
            int old = p.getColor();
            p.setColor(color);
            c.drawRect(left, top, right, bottom, p);
            p.setColor(old);
        }
    }
}
