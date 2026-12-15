//! Opt-in smoke test for the performance probes.
//!
//! ```bash
//! ANDROID_DESKTOP_TEST_SERIAL=99161FFAZ00AMH \
//! ANDROID_DESKTOP_TEST_PACKAGE=com.x8bit.bitwarden \
//!   cargo test -p scrcpy-engine --test device_perf -- --nocapture
//! ```

use scrcpy_engine::{perf, Adb};

#[test]
fn device_perf_smoke() {
    let Ok(serial) = std::env::var("ANDROID_DESKTOP_TEST_SERIAL") else {
        eprintln!("skipping device perf smoke test (ANDROID_DESKTOP_TEST_SERIAL not set)");
        return;
    };
    let package = std::env::var("ANDROID_DESKTOP_TEST_PACKAGE")
        .unwrap_or_else(|_| "com.android.settings".to_string());
    let adb = Adb::from_env();

    let layers = adb
        .shell(&serial, "dumpsys SurfaceFlinger --list")
        .expect("list surface layers");
    eprintln!(
        "surface layer from list: {:?}",
        perf::find_surface_layer(&layers, &package)
    );
    let session = perf::prepare(&adb, &serial, &package, false).expect("prepare perf session");
    assert!(session.uid > 0, "invalid uid");
    assert_eq!(session.uid_label, perf::uid_label(session.uid));
    assert!(session.activity.contains('/'), "invalid launcher component");

    let sample = perf::sample(
        &adb,
        &serial,
        &package,
        session.uid,
        true,
        session.surface_layer.as_deref(),
    )
    .expect("sample perf");
    assert!(sample.battery.scale > 0, "invalid battery scale");
    assert!(sample.battery.level <= sample.battery.scale);
    if let Some(power) = sample.power {
        assert!(power.uid_power_mah >= 0.0);
    }

    let launch = perf::measure_launch(&adb, &serial, &package, false).expect("measure launch");
    assert_eq!(launch.status, "ok");
    assert!(!launch.activity.is_empty());
    assert!(!launch.launch_state.is_empty());
    eprintln!(
        "perf smoke: {} uid={} ({}) surface={:?} present={:?} launch={} total={}ms wait={}ms",
        package,
        session.uid,
        session.uid_label,
        session.surface_layer,
        sample
            .present
            .as_ref()
            .map(|present| (present.refresh_hz, present.fps, present.frames)),
        launch.launch_state,
        launch.total_ms,
        launch.wait_ms
    );
}
