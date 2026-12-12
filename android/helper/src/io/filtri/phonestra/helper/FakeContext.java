/*
 * Derived from scrcpy 5.0.1, server/src/main/java/com/genymobile/scrcpy/FakeContext.java and
 * wrappers/ActivityManager.java (getContentProviderExternal)
 * (https://github.com/Genymobile/scrcpy, tag v5.0.1).
 *
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 *
 * Licensed under the Apache License, Version 2.0 (the "License"); you may not use this file except
 * in compliance with the License. You may obtain a copy of the License at
 * http://www.apache.org/licenses/LICENSE-2.0 (also third_party/scrcpy/LICENSE in this repository).
 * Unless required by applicable law or agreed to in writing, software distributed under the License
 * is distributed on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express
 * or implied. See the License for the specific language governing permissions and limitations under
 * the License.
 *
 * Modified for Phonestra (2026): package name; the ContentResolver also serves *unstable*
 * providers (scrcpy's returns null, which makes openInputStream/openOutputStream fail) and
 * releases every external provider reference it took (removeContentProviderExternal), because the
 * helper reads other apps' providers for as long as a session runs; the activity manager is
 * reached directly instead of through scrcpy's wrapper classes.
 */
package io.filtri.phonestra.helper;

import android.content.AttributionSource;
import android.content.ContentResolver;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.IContentProvider;
import android.os.Binder;
import android.os.IBinder;
import android.os.Process;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.IdentityHashMap;

/** A Context that impersonates com.android.shell (the shell user's package). */
final class FakeContext extends ContextWrapper {

    static final String PACKAGE_NAME = "com.android.shell";
    /** User 0 (scrcpy passes its ROOT_UID constant, 0, as the user id). */
    private static final int USER_SYSTEM = 0;

    private static final FakeContext INSTANCE = new FakeContext();

    static FakeContext get() {
        return INSTANCE;
    }

    /** Provider references we hold: provider object → {authority, token}. */
    private static final IdentityHashMap<Object, Object[]> HANDLES = new IdentityHashMap<>();

    private final ContentResolver contentResolver = new ContentResolver(this) {
        @SuppressWarnings({"unused", "ProtectedMemberInFinalClass"})
        // @Override (hidden in the SDK)
        protected IContentProvider acquireProvider(Context c, String name) {
            return acquireExternal(name);
        }

        @SuppressWarnings("unused")
        // @Override (hidden)
        public boolean releaseProvider(IContentProvider icp) {
            return releaseExternal(icp);
        }

        @SuppressWarnings({"unused", "ProtectedMemberInFinalClass"})
        // @Override (hidden)
        protected IContentProvider acquireUnstableProvider(Context c, String name) {
            return acquireExternal(name);
        }

        @SuppressWarnings("unused")
        // @Override (hidden)
        public boolean releaseUnstableProvider(IContentProvider icp) {
            return releaseExternal(icp);
        }

        @SuppressWarnings("unused")
        // @Override (hidden)
        public void unstableProviderDied(IContentProvider icp) {
            releaseExternal(icp);
        }
    };

    private FakeContext() {
        super(Workarounds.getSystemContext());
    }

    @Override
    public String getPackageName() {
        return PACKAGE_NAME;
    }

    @Override
    public String getOpPackageName() {
        return PACKAGE_NAME;
    }

    @Override
    public AttributionSource getAttributionSource() {
        // Only called on Android 12+ (API 31), where AttributionSource exists.
        AttributionSource.Builder builder = new AttributionSource.Builder(Process.SHELL_UID);
        builder.setPackageName(PACKAGE_NAME);
        return builder.build();
    }

    // @Override on Android 14+ SDKs
    @SuppressWarnings("unused")
    public int getDeviceId() {
        return 0;
    }

    @Override
    public Context getApplicationContext() {
        return this;
    }

    @Override
    public Context createPackageContext(String packageName, int flags) {
        return this;
    }

    @Override
    public ContentResolver getContentResolver() {
        return contentResolver;
    }

    @Override
    public Object getSystemService(String name) {
        Object service = super.getSystemService(name);
        if (service == null) {
            return null;
        }
        // "semclipboard" is a Samsung-internal service (scrcpy issues #6224, #6523).
        if (Context.CLIPBOARD_SERVICE.equals(name) || "semclipboard".equals(name) || Context.ACTIVITY_SERVICE.equals(name)) {
            try {
                Field field = service.getClass().getDeclaredField("mContext");
                field.setAccessible(true);
                field.set(service, this);
            } catch (ReflectiveOperationException e) {
                throw new RuntimeException(e);
            }
        }
        return service;
    }

    // ---- external content providers (the shell's way to reach a ContentProvider) ----------------

    private static Object activityManager;

    private static synchronized Object activityManager() throws ReflectiveOperationException {
        if (activityManager == null) {
            try {
                activityManager = Class.forName("android.app.ActivityManager").getMethod("getService").invoke(null);
            } catch (ReflectiveOperationException e) {
                activityManager = Class.forName("android.app.ActivityManagerNative").getMethod("getDefault").invoke(null);
            }
        }
        return activityManager;
    }

    /** IActivityManager.getContentProviderExternal(name, user, token, tag).provider, or null. */
    static IContentProvider acquireExternal(String name) {
        IBinder token = new Binder();
        try {
            Object am = activityManager();
            Object holder;
            try {
                Method m = am.getClass().getMethod("getContentProviderExternal", String.class, int.class, IBinder.class, String.class);
                holder = m.invoke(am, name, USER_SYSTEM, token, null);
            } catch (NoSuchMethodException e) {
                Method m = am.getClass().getMethod("getContentProviderExternal", String.class, int.class, IBinder.class);
                holder = m.invoke(am, name, USER_SYSTEM, token);
            }
            if (holder == null) {
                return null;
            }
            Field providerField = holder.getClass().getDeclaredField("provider");
            providerField.setAccessible(true);
            IContentProvider provider = (IContentProvider) providerField.get(holder);
            if (provider != null) {
                synchronized (HANDLES) {
                    HANDLES.put(provider, new Object[] {name, token});
                }
            }
            return provider;
        } catch (ReflectiveOperationException e) {
            Main.log("WARN: could not reach the content provider " + name + ": " + e);
            return null;
        }
    }

    /** removeContentProviderExternal for a provider from {@link #acquireExternal}. */
    static boolean releaseExternal(Object provider) {
        Object[] handle;
        synchronized (HANDLES) {
            handle = HANDLES.remove(provider);
        }
        if (handle == null) {
            return false;
        }
        try {
            Object am = activityManager();
            try {
                am.getClass().getMethod("removeContentProviderExternalAsUser", String.class, IBinder.class, int.class)
                        .invoke(am, handle[0], handle[1], USER_SYSTEM);
            } catch (NoSuchMethodException e) {
                am.getClass().getMethod("removeContentProviderExternal", String.class, IBinder.class).invoke(am, handle[0], handle[1]);
            }
        } catch (ReflectiveOperationException e) {
            Main.debug("could not release the content provider " + handle[0] + ": " + e);
        }
        return true;
    }
}
