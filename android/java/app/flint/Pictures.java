package app.flint;

import android.app.Dialog;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.graphics.BitmapFactory;
import android.os.Build;
import android.widget.ImageView;
import java.io.File;
import java.io.IOException;
import java.util.function.Consumer;

/** Reads pictures, and shows them large. */
final class Pictures {
    private Pictures() {}

    /** Reads a picture, not larger than needed. */
    static void read(File file, int width, Consumer<Bitmap> then) {
        Core.work(() -> {
            Bitmap found = decode(file, width);
            Core.MAIN.post(() -> then.accept(found));
        });
    }

    private static Bitmap decode(File file, int width) {
        if (Build.VERSION.SDK_INT >= 28) {
            try {
                return ImageDecoder.decodeBitmap(ImageDecoder.createSource(file), (d, info, s) -> {
                    d.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                    int w = info.getSize().getWidth(), h = info.getSize().getHeight();
                    if (w > width) {
                        d.setTargetSize(width, Math.max(1, Math.round(h * (float) width / w)));
                    }
                });
            } catch (IOException e) {
                return null;
            }
        }
        BitmapFactory.Options o = new BitmapFactory.Options();
        o.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(file.getPath(), o);
        o.inSampleSize = Math.max(1, o.outWidth / width);
        o.inJustDecodeBounds = false;
        return BitmapFactory.decodeFile(file.getPath(), o);
    }

    static void show(Main app, Bitmap picture) {
        Dialog d = new Dialog(app, android.R.style.Theme_Black_NoTitleBar_Fullscreen);
        ImageView v = new ImageView(app);
        v.setImageBitmap(picture);
        v.setContentDescription("Picture");
        v.setOnClickListener(x -> d.dismiss());
        d.setContentView(v);
        d.show();
    }

    /** Opens a file that is not a note. */
    static void open(Main app, File file) {
        read(file, app.getResources().getDisplayMetrics().widthPixels * 2, picture -> {
            if (picture != null) {
                show(app, picture);
            } else {
                app.say("Flint only shows notes and pictures on a phone");
            }
        });
    }
}
