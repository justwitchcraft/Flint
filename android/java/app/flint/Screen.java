package app.flint;

import android.view.View;
import org.json.JSONObject;

/** Something that fills the window. */
abstract class Screen {
    final Main app;
    final Look look;
    View view;

    Screen(Main app) {
        this.app = app;
        this.look = app.look;
    }

    /** It can be seen now, for the first time or again. */
    void shown() {}

    /** Something else is there now, or Flint is about to be left. */
    void hidden() {}

    /** Files may be different, for example because of another device. */
    void changed() {}

    /** How syncing goes. */
    void status(JSONObject status) {}

    /** Whether the bar at the foot belongs to it. */
    boolean bar() {
        return true;
    }
}
