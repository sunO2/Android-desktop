//! Opt-in smoke test for the developer-tool ADB commands.
//!
//! Set `ANDROID_DESKTOP_TEST_SERIAL` (and optionally
//! `ANDROID_DESKTOP_TEST_PACKAGE`) to run against a real device:
//!
//! ```bash
//! ANDROID_DESKTOP_TEST_SERIAL=99161FFAZ00AMH \
//!   cargo test -p scrcpy-engine --test device_tools -- --nocapture
//! ```
//!
//! Without the variable the test is skipped, so CI does not need a device.

use scrcpy_engine::Adb;

#[test]
fn device_tools_smoke() {
    let Ok(serial) = std::env::var("ANDROID_DESKTOP_TEST_SERIAL") else {
        eprintln!("skipping device tools smoke test (ANDROID_DESKTOP_TEST_SERIAL not set)");
        return;
    };
    let package = std::env::var("ANDROID_DESKTOP_TEST_PACKAGE")
        .unwrap_or_else(|_| "com.android.settings".to_string());
    let adb = Adb::from_env();

    let model = adb
        .shell(&serial, "getprop ro.product.model")
        .expect("read device model");
    assert!(!model.trim().is_empty(), "device model is empty");

    let png = adb.screenshot_png(&serial).expect("capture screenshot");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "screenshot is not a PNG");

    let logcat = adb
        .logcat(&serial, None, 50, Some("I"))
        .expect("read logcat");
    assert!(
        logcat.is_empty() || logcat.lines().count() <= 51,
        "logcat returned too many lines"
    );

    let package_logcat = adb
        .logcat(&serial, Some(&package), 20, Some("I"))
        .expect("read package logcat");
    assert!(package_logcat.len() <= 512 * 1024);

    let hierarchy = adb.dump_ui_hierarchy(&serial).expect("dump UI hierarchy");
    let view_dump = adb
        .dump_view_hierarchy(&serial)
        .expect("dump Android View hierarchy");
    assert!(view_dump.contains("View Hierarchy:"));
    assert!(
        hierarchy.contains("<hierarchy"),
        "UI hierarchy missing root"
    );
    assert!(hierarchy.contains("bounds="), "UI hierarchy missing bounds");

    let perf_session = scrcpy_engine::perf::prepare(&adb, &serial, &package, false)
        .expect("prepare performance session");
    assert!(perf_session.uid > 0, "invalid perf uid");
    assert_eq!(
        perf_session.uid_label,
        scrcpy_engine::perf::uid_label(perf_session.uid)
    );
    let perf_sample = scrcpy_engine::perf::sample(
        &adb,
        &serial,
        &package,
        perf_session.uid,
        true,
        perf_session.surface_layer.as_deref(),
    )
    .expect("take performance sample");
    assert!(perf_sample.battery.scale > 0);
    assert!(perf_sample.battery.level <= perf_sample.battery.scale);
    let launch = scrcpy_engine::perf::measure_launch(&adb, &serial, &package, false)
        .expect("measure launch");
    assert_eq!(launch.status, "ok");
    assert!(!launch.activity.is_empty(), "launch activity is empty");
    assert!(!launch.launch_state.is_empty(), "launch state is empty");

    let info = adb
        .package_info(&serial, &package)
        .expect("read package info");
    assert!(info.contains("versionName"), "package info: {info}");

    let apk = adb.apk_path(&serial, &package).expect("resolve APK path");
    assert!(apk.ends_with(".apk"), "unexpected APK path: {apk}");

    let destination = std::env::temp_dir().join(format!(
        "android-desktop-device-tools-{}.apk",
        std::process::id()
    ));
    adb.pull(&serial, &apk, &destination).expect("pull APK");
    let size = destination.metadata().expect("pulled APK metadata").len();
    assert!(size > 0, "pulled APK is empty");
    std::fs::remove_file(&destination).ok();
}
