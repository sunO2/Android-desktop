package com.androiddesktop.helper;

import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.os.Looper;

import java.io.ByteArrayOutputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.Locale;

/**
 * Runs on the device through `app_process` (shell uid, no Shizuku/root) and
 * prints a JSON array of launchable apps with label, version and a rendered
 * 128x128 PNG icon (data URL).
 *
 * Usage:
 *   CLASSPATH=/data/local/tmp/android-desktop-helper.dex \
 *     app_process / com.androiddesktop.helper.Apps
 */
public final class Apps {
    private static final String SHELL_PACKAGE = "com.android.shell";
    private static final int ICON_SIZE = 128;

    /** Context wrapper that identifies as the shell package, like scrcpy's FakeContext. */
    private static final class ShellContext extends ContextWrapper {
        ShellContext(Context base) {
            super(base);
        }

        @Override
        public String getPackageName() {
            return SHELL_PACKAGE;
        }

        @Override
        public String getOpPackageName() {
            return SHELL_PACKAGE;
        }

        @Override
        public Context getApplicationContext() {
            return this;
        }

        @Override
        public Context createPackageContext(String packageName, int flags) {
            return this;
        }
    }

    private Apps() {
    }

    public static void main(String[] args) {
        try {
            Context context = createShellContext();
            PackageManager pm = context.getPackageManager();
            System.out.println(listApps(pm));
        } catch (Throwable error) {
            error.printStackTrace(System.err);
            System.exit(1);
        }
    }

    private static Context createShellContext() throws Exception {
        Context base = systemContext();
        if (base == null) {
            throw new IllegalStateException("could not obtain the system context");
        }
        return new ShellContext(base);
    }

    private static Context systemContext() throws Exception {
        if (Looper.myLooper() == null) {
            Looper.prepareMainLooper();
        }
        Class<?> activityThreadClass = Class.forName("android.app.ActivityThread");

        // Preferred: ActivityThread.systemMain() initializes a usable system context.
        try {
            Method systemMain = activityThreadClass.getDeclaredMethod("systemMain");
            systemMain.setAccessible(true);
            Object thread = systemMain.invoke(null);
            Method getSystemContext = activityThreadClass.getDeclaredMethod("getSystemContext");
            getSystemContext.setAccessible(true);
            Context context = (Context) getSystemContext.invoke(thread);
            if (context != null) {
                return context;
            }
        } catch (Throwable ignored) {
            // Fall through to the constructor-based initialization below.
        }

        Constructor<?> constructor = activityThreadClass.getDeclaredConstructor();
        constructor.setAccessible(true);
        Object thread = constructor.newInstance();
        Field current = activityThreadClass.getDeclaredField("sCurrentActivityThread");
        current.setAccessible(true);
        current.set(null, thread);
        Field systemThread = activityThreadClass.getDeclaredField("mSystemThread");
        systemThread.setAccessible(true);
        systemThread.setBoolean(thread, true);

        Method getSystemContext = activityThreadClass.getDeclaredMethod("getSystemContext");
        getSystemContext.setAccessible(true);
        return (Context) getSystemContext.invoke(thread);
    }

    private static String listApps(PackageManager pm) {
        StringBuilder json = new StringBuilder(256 * 1024);
        json.append('[');
        boolean first = true;

        for (ApplicationInfo info : pm.getInstalledApplications(0)) {
            if (!info.enabled) {
                continue;
            }
            Intent launch = launchIntent(pm, info.packageName);
            if (launch == null) {
                continue;
            }

            String label = null;
            try {
                CharSequence text = pm.getApplicationLabel(info);
                if (text != null) {
                    label = text.toString();
                }
            } catch (Throwable ignored) {
            }
            if (label == null || label.isEmpty()) {
                label = info.packageName;
            }

            String versionName = "";
            long versionCode = 0;
            try {
                PackageInfo packageInfo = pm.getPackageInfo(info.packageName, 0);
                if (packageInfo.versionName != null) {
                    versionName = packageInfo.versionName;
                }
                if (Build.VERSION.SDK_INT >= 28) {
                    versionCode = packageInfo.getLongVersionCode();
                } else {
                    versionCode = packageInfo.versionCode;
                }
            } catch (Throwable ignored) {
            }

            String icon = null;
            try {
                Drawable drawable = pm.getApplicationIcon(info);
                icon = renderIcon(drawable);
            } catch (Throwable ignored) {
            }

            boolean system = (info.flags
                    & (ApplicationInfo.FLAG_SYSTEM | ApplicationInfo.FLAG_UPDATED_SYSTEM_APP)) != 0;

            if (!first) {
                json.append(',');
            }
            first = false;
            json.append('{');
            json.append("\"package\":").append(quote(info.packageName)).append(',');
            json.append("\"label\":").append(quote(label)).append(',');
            json.append("\"versionName\":").append(quote(versionName)).append(',');
            json.append("\"versionCode\":").append(versionCode).append(',');
            json.append("\"system\":").append(system).append(',');
            json.append("\"icon\":");
            if (icon == null) {
                json.append("null");
            } else {
                json.append(quote(icon));
            }
            json.append('}');
        }

        json.append(']');
        return json.toString();
    }

    private static Intent launchIntent(PackageManager pm, String packageName) {
        Intent intent = pm.getLaunchIntentForPackage(packageName);
        if (intent != null) {
            return intent;
        }
        try {
            Method leanback = PackageManager.class.getMethod(
                    "getLeanbackLaunchIntentForPackage", String.class);
            Object result = leanback.invoke(pm, packageName);
            if (result instanceof Intent) {
                return (Intent) result;
            }
        } catch (Throwable ignored) {
        }
        return null;
    }

    private static String renderIcon(Drawable drawable) {
        if (drawable == null) {
            return null;
        }
        Bitmap bitmap = Bitmap.createBitmap(ICON_SIZE, ICON_SIZE, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(bitmap);
        drawable.setBounds(0, 0, ICON_SIZE, ICON_SIZE);
        drawable.draw(canvas);
        ByteArrayOutputStream output = new ByteArrayOutputStream(8 * 1024);
        if (!bitmap.compress(Bitmap.CompressFormat.PNG, 100, output)) {
            return null;
        }
        return "data:image/png;base64," + android.util.Base64.encodeToString(
                output.toByteArray(), android.util.Base64.NO_WRAP);
    }

    private static String quote(String value) {
        StringBuilder out = new StringBuilder(value.length() + 2);
        out.append('"');
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            switch (c) {
                case '"':
                    out.append("\\\"");
                    break;
                case '\\':
                    out.append("\\\\");
                    break;
                case '\n':
                    out.append("\\n");
                    break;
                case '\r':
                    out.append("\\r");
                    break;
                case '\t':
                    out.append("\\t");
                    break;
                default:
                    if (c < 0x20) {
                        out.append(String.format(Locale.ROOT, "\\u%04x", (int) c));
                    } else {
                        out.append(c);
                    }
            }
        }
        out.append('"');
        return out.toString();
    }
}
