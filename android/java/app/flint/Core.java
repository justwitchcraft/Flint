package app.flint;

import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.Consumer;
import org.json.JSONException;
import org.json.JSONObject;

/** The part of Flint that is written in Rust and knows everything about notes. */
final class Core {
    static {
        System.loadLibrary("flint");
    }

    static final Handler MAIN = new Handler(Looper.getMainLooper());

    /** Everything that reads or changes files happens here, one after the other. */
    private static final ExecutorService WORK = Executors.newSingleThreadExecutor();

    /** Calls to a server take a while, and nothing else should have to wait for them. */
    private static final ExecutorService FAR = Executors.newCachedThreadPool();

    private Core() {}

    private static native byte[] call(byte[] ask);

    private static native int[] look(byte[] text, int from, int to);

    /** Puts names and values that take turns into a question. */
    static JSONObject question(String what, Object... more) {
        JSONObject ask = new JSONObject();
        try {
            ask.put("do", what);
            for (int i = 0; i + 1 < more.length; i += 2) {
                ask.put((String) more[i], more[i + 1]);
            }
        } catch (JSONException e) {
            throw new IllegalArgumentException(e);
        }
        return ask;
    }

    static JSONObject now(JSONObject ask) {
        byte[] answer = call(ask.toString().getBytes(StandardCharsets.UTF_8));
        try {
            return new JSONObject(new String(answer, StandardCharsets.UTF_8));
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    static void ask(JSONObject ask, Consumer<JSONObject> then) {
        run(WORK, ask, then);
    }

    static void askFar(JSONObject ask, Consumer<JSONObject> then) {
        run(FAR, ask, then);
    }

    private static void run(ExecutorService where, JSONObject ask, Consumer<JSONObject> then) {
        where.execute(() -> {
            JSONObject answer = now(ask);
            MAIN.post(() -> then.accept(answer));
        });
    }

    /** Does something else with files, in turn with the questions. */
    static void work(Runnable what) {
        WORK.execute(what);
    }

    static int[] looks(String text, int from, int to) {
        return look(text.getBytes(StandardCharsets.UTF_8), from, to);
    }

    /** The answer to a key, or nothing. JSON has its own idea of what nothing is. */
    static String text(JSONObject from, String key) {
        return from.isNull(key) ? null : from.optString(key);
    }

    static JSONObject open(File root, File state, boolean make) {
        return question("open", "root", root.getPath(), "state", state.getPath(),
                "device", Build.MODEL, "make", make);
    }
}
