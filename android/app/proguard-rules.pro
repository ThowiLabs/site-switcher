# Keep kotlinx.serialization serializers & @JavascriptInterface bridges
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt

-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class org.siteswitcher.android.data.**$$serializer { *; }
-keepclassmembers class org.siteswitcher.android.data.** {
    *** Companion;
}
-keepclasseswithmembers class org.siteswitcher.android.data.** {
    kotlinx.serialization.KSerializer serializer(...);
}

-keepclassmembers class org.siteswitcher.android.webview.SiteJsBridge {
    @android.webkit.JavascriptInterface <methods>;
}
