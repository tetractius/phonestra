package android.content;

/**
 * Compile-time stub only (not in the helper jar). `android.content.IContentProvider` is hidden in
 * the SDK's android.jar, but {@link io.filtri.phonestra.helper.FakeContext}'s ContentResolver must
 * override hidden methods that use the type; at run time the phone's own class is used. Same trick
 * as scrcpy's `server/src/main/java/android/content/IContentProvider.java` (Apache-2.0).
 */
public interface IContentProvider {
}
