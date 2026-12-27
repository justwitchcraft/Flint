package app.flint;

import android.content.Context;
import android.content.res.Configuration;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.InputType;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Colors, fonts and the small pieces that all screens are made of. */
final class Look {
    /** The same ones as on a computer: violet, ember, rose, sky, moss and gold. */
    static final int[] ACCENTS = {0xffb088f9, 0xfff08a4b, 0xffee7ca4, 0xff6cb4ee, 0xff86c07a, 0xffddb24e};

    private static Typeface regular, medium, bold, italic, boldItalic;

    final Context context;
    final boolean dark;
    final int page, inset, raised, line, text, muted, faint, accent, soft, mark, amber, red;
    final float size;
    private final float density;

    Look(Context context, Prefs prefs) {
        this.context = context;
        int night = context.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        dark = night == Configuration.UI_MODE_NIGHT_YES;
        density = context.getResources().getDisplayMetrics().density;
        size = prefs.size();
        page = context.getColor(R.color.page);
        raised = context.getColor(R.color.raised);
        int raw = prefs.accent();
        accent = readable(raw);
        inset = grey(dark ? 0x2b : 0xf0, raw);
        line = grey(dark ? 0x38 : 0xdf, raw);
        text = grey(dark ? 0xe4 : 0x24, raw);
        muted = grey(dark ? 0xa2 : 0x66, raw);
        faint = grey(dark ? 0x74 : 0x92, raw);
        soft = mix(page, accent, dark ? 0.24f : 0.16f);
        mark = dark ? 0xff5a4a1e : 0xfffbe9a6;
        amber = dark ? 0xffe3a857 : 0xff9a6411;
        red = dark ? 0xffe5736b : 0xffbb3f38;
        fonts();
    }

    private void fonts() {
        if (regular == null) {
            regular = font("Inter.ttf", 400);
            medium = font("Inter.ttf", 560);
            bold = font("Inter.ttf", 680);
            italic = font("Inter-Italic.ttf", 400);
            boldItalic = font("Inter-Italic.ttf", 680);
        }
    }

    private Typeface font(String name, int weight) {
        Typeface made = new Typeface.Builder(context.getAssets(), name)
                .setFontVariationSettings("'wght' " + weight).build();
        return made == null ? Typeface.DEFAULT : made;
    }

    static Typeface regular() {
        return regular;
    }

    static Typeface medium() {
        return medium;
    }

    static Typeface bold() {
        return bold;
    }

    static Typeface with(Typeface old, boolean strong, boolean slanted) {
        strong |= old == bold || old == boldItalic;
        slanted |= old == italic || old == boldItalic;
        return strong ? slanted ? boldItalic : bold : slanted ? italic : regular;
    }

    static int mix(int a, int b, float t) {
        return Color.rgb(
                Math.round(Color.red(a) + (Color.red(b) - Color.red(a)) * t),
                Math.round(Color.green(a) + (Color.green(b) - Color.green(a)) * t),
                Math.round(Color.blue(a) + (Color.blue(b) - Color.blue(a)) * t));
    }

    private int grey(int v, int tint) {
        return mix(Color.rgb(v, v, v), tint, dark ? 0.045f : 0.03f);
    }

    /** Any color can be chosen, so it is shifted until text in it can be read. */
    private int readable(int color) {
        for (int i = 0; i <= 20; i++) {
            int c = mix(color, dark ? Color.WHITE : Color.BLACK, i * 0.05f);
            float a = Color.luminance(c), b = Color.luminance(page);
            if ((Math.max(a, b) + 0.05f) / (Math.min(a, b) + 0.05f) >= 4.5f) {
                return c;
            }
        }
        return color;
    }

    int dp(float v) {
        return Math.round(v * density);
    }

    float sp(float v) {
        return TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, v,
                context.getResources().getDisplayMetrics());
    }

    TextView text(CharSequence what, float size, int color) {
        TextView v = new TextView(context);
        v.setText(what);
        v.setTextSize(size);
        v.setTextColor(color);
        v.setTypeface(regular);
        return v;
    }

    TextView title(CharSequence what, float size) {
        TextView v = text(what, size, text);
        v.setTypeface(bold);
        v.setSingleLine();
        v.setEllipsize(TextUtils.TruncateAt.END);
        return v;
    }

    /** The name of a group of things. */
    TextView heading(CharSequence what) {
        TextView v = text(what, 13, muted);
        v.setTypeface(medium);
        v.setPadding(dp(20), dp(22), dp(20), dp(8));
        return v;
    }

    EditText field(String hint) {
        EditText v = new EditText(context);
        v.setHint(hint);
        v.setTypeface(regular);
        v.setTextSize(16);
        v.setTextColor(text);
        v.setHintTextColor(faint);
        v.setHighlightColor(mix(page, accent, 0.4f));
        v.setSingleLine();
        v.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        v.setTypeface(regular);
        v.setBackground(shape(inset, 14));
        v.setPadding(dp(16), 0, dp(16), 0);
        v.setMinHeight(dp(48));
        if (android.os.Build.VERSION.SDK_INT >= 29) {
            GradientDrawable cursor = shape(accent, 1);
            cursor.setSize(dp(2), 0);
            v.setTextCursorDrawable(cursor);
        }
        return v;
    }

    GradientDrawable shape(int color, float radius) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(dp(radius));
        return d;
    }

    /** What answers to a touch. Without a color of its own, only the touch is seen. */
    Drawable touch(Drawable back, float radius) {
        int ripple = (text & 0xffffff) | 0x22000000;
        return new RippleDrawable(ColorStateList.valueOf(ripple), back, shape(Color.WHITE, radius));
    }

    ImageView icon(int id, String says, int color, Runnable then) {
        ImageView v = new ImageView(context);
        v.setImageResource(id);
        v.setColorFilter(color);
        v.setContentDescription(says);
        v.setTooltipText(says);
        v.setScaleType(ImageView.ScaleType.CENTER);
        v.setBackground(touch(null, 24));
        v.setMinimumWidth(dp(48));
        v.setMinimumHeight(dp(48));
        if (then != null) {
            v.setOnClickListener(x -> then.run());
        }
        return v;
    }

    TextView button(String says, boolean main, Runnable then) {
        TextView v = text(says, 15.5f, main ? (dark ? 0xff1b1a1e : Color.WHITE) : text);
        v.setTypeface(medium);
        v.setGravity(Gravity.CENTER);
        v.setMinHeight(dp(50));
        v.setPadding(dp(22), 0, dp(22), 0);
        v.setBackground(touch(shape(main ? accent : inset, 16), 16));
        v.setOnClickListener(x -> then.run());
        return v;
    }

    LinearLayout row() {
        LinearLayout v = new LinearLayout(context);
        v.setGravity(Gravity.CENTER_VERTICAL);
        return v;
    }

    LinearLayout column() {
        LinearLayout v = new LinearLayout(context);
        v.setOrientation(LinearLayout.VERTICAL);
        return v;
    }

    /** Layout of something in a row or column. Zero with a weight takes what is left. */
    static LinearLayout.LayoutParams size(int width, int height, float weight) {
        return new LinearLayout.LayoutParams(width, height, weight);
    }

    static LinearLayout.LayoutParams wide() {
        return size(-1, -2, 0);
    }

    LinearLayout.LayoutParams below(float gap) {
        LinearLayout.LayoutParams p = wide();
        p.topMargin = dp(gap);
        return p;
    }

    View space(float height) {
        View v = new View(context);
        v.setLayoutParams(size(-1, dp(height), 0));
        return v;
    }
}
