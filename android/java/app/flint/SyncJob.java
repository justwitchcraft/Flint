package app.flint;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.os.Build;
import java.io.File;

/** Keeps the notes the same as on the server while no screen of Flint can be seen. */
public final class SyncJob extends JobService {
    private static final int SOON = 1, REGULARLY = 2;
    private static final long HOUR = 60 * 60 * 1000;

    /** Plans the next times, or none if there is no server any more. */
    static void plan(Context context, boolean connected) {
        JobScheduler jobs = context.getSystemService(JobScheduler.class);
        if (!connected) {
            jobs.cancelAll();
            return;
        }
        // What was written last is usually sent right away. This is for when that did not work.
        jobs.schedule(job(context, SOON).setMinimumLatency(15_000).build());
        if (jobs.getPendingJob(REGULARLY) == null) {
            jobs.schedule(job(context, REGULARLY).setPeriodic(HOUR).build());
        }
    }

    private static JobInfo.Builder job(Context context, int id) {
        return new JobInfo.Builder(id, new ComponentName(context, SyncJob.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPersisted(true);
    }

    @Override
    public boolean onStartJob(JobParameters job) {
        Prefs prefs = new Prefs(this);
        File root = prefs.root();
        if (root == null) {
            return false;
        }
        Core.askFar(Core.question("once", "root", root.getPath(),
                "state", prefs.state(root).getPath(), "device", Build.MODEL), answer ->
                // The next regular time is soon enough to try again.
                jobFinished(job, false));
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters job) {
        return false;
    }
}
