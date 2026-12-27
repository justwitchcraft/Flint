package app.flint;

import android.view.Gravity;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

/** What is there before there are notes. */
final class WelcomeScreen extends Screen {
    WelcomeScreen(Main app) {
        super(app);
        LinearLayout page = look.column();
        page.setGravity(Gravity.CENTER);
        page.setPadding(look.dp(28), look.dp(24), look.dp(28), look.dp(24));
        ImageView stone = new ImageView(app);
        stone.setImageResource(R.drawable.stone);
        page.addView(stone, Look.size(look.dp(150), look.dp(150), 0));
        TextView name = look.title("Flint", 30);
        name.setGravity(Gravity.CENTER);
        page.addView(name, Look.wide());
        TextView what = look.text("Your notes, as plain files.", 16, look.muted);
        what.setGravity(Gravity.CENTER);
        what.setPadding(0, look.dp(6), 0, look.dp(36));
        page.addView(what, Look.wide());
        page.addView(look.button("Connect to my server", true, () -> {
            Folders.open(app, app.prefs.own(), true);
            app.push(new SettingsScreen(app));
        }), Look.wide());
        page.addView(look.button("Start with an empty folder", false, () ->
                Folders.open(app, app.prefs.own(), true)), look.below(10));
        page.addView(look.button("Open a folder on this phone", false, () ->
                Folders.choose(app)), look.below(10));
        ScrollView scroll = new ScrollView(app);
        scroll.setFillViewport(true);
        scroll.addView(page);
        view = scroll;
    }

    @Override
    boolean bar() {
        return false;
    }
}
