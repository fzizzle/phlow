#![cfg(target_os = "linux")]

use crate::common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::{child, is_child, isolated, without_bus};
use phlow_app::portal::{reduced_motion, watch_reduced_motion};
use phlow_ui::MotionPref;
use zbus::object_server::SignalEmitter;
use zbus::{OwnedVariant, Variant};

#[test]
fn reduced_motion_precedence() {
    assert!(reduced_motion(MotionPref::Reduced, Some(false)));
    assert!(!reduced_motion(MotionPref::Full, Some(true)));
    assert!(reduced_motion(MotionPref::System, Some(true)));
    assert!(!reduced_motion(MotionPref::System, None));
    assert!(!reduced_motion(MotionPref::System, Some(false)));
    assert!(reduced_motion(MotionPref::Reduced, None));
    assert!(!reduced_motion(MotionPref::Full, None));
}

struct FakePortalSettings {
    reduced: Arc<AtomicU32>,
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl FakePortalSettings {
    async fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedVariant> {
        if namespace == "org.freedesktop.appearance" && key == "reduced-motion" {
            let v: OwnedVariant = self.reduced.load(Ordering::SeqCst).into();
            // XDG Desktop Portal Settings.Read returns a variant wrapping a variant.
            let outer: OwnedVariant = Variant::from(v)
                .try_to_owned()
                .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
            Ok(outer)
        } else {
            Err(zbus::fdo::Error::Failed(format!("unknown setting {namespace}.{key}")))
        }
    }

    #[zbus(signal)]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: Variant<'_>,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    async fn version(&self) -> u32 {
        2
    }
}

#[test]
fn portal_reads_initial_and_follows_changes() {
    isolated("portal_reads_initial_and_follows_changes", Some("rt"), || {
        let reduced = Arc::new(AtomicU32::new(1));
        let conn = futures::executor::block_on(async {
            zbus::conn::Builder::session()
                .name("org.freedesktop.portal.Desktop")
                .serve_at("/org/freedesktop/portal/desktop", FakePortalSettings { reduced: reduced.clone() })
                .build()
                .await
                .expect("start fake portal")
        });

        let watch = watch_reduced_motion();
        let initial = watch.rx().recv_timeout(Duration::from_secs(5)).expect("initial portal value");
        assert_eq!(initial, Some(true));

        let iface = futures::executor::block_on(
            conn.object_server()
                .interface::<_, FakePortalSettings>("/org/freedesktop/portal/desktop"),
        )
        .expect("fake portal iface");

        // Unrelated setting change must not trigger a reduced-motion update.
        futures::executor::block_on(FakePortalSettings::setting_changed(
            iface.signal_emitter(),
            "org.freedesktop.appearance",
            "color-scheme",
            Variant::from(1u32),
        ))
        .expect("emit unrelated signal");
        assert!(watch.rx().recv_timeout(Duration::from_millis(150)).is_err());

        // Flip reduced-motion to 0 (NoPreference).
        reduced.store(0, Ordering::SeqCst);
        futures::executor::block_on(FakePortalSettings::setting_changed(
            iface.signal_emitter(),
            "org.freedesktop.appearance",
            "reduced-motion",
            Variant::from(0u32),
        ))
        .expect("emit reduced-motion=0");
        assert_eq!(watch.rx().recv_timeout(Duration::from_secs(5)).expect("changed to false"), Some(false));

        // Flip back to 1 (ReducedMotion).
        reduced.store(1, Ordering::SeqCst);
        futures::executor::block_on(FakePortalSettings::setting_changed(
            iface.signal_emitter(),
            "org.freedesktop.appearance",
            "reduced-motion",
            Variant::from(1u32),
        ))
        .expect("emit reduced-motion=1");
        assert_eq!(watch.rx().recv_timeout(Duration::from_secs(5)).expect("changed to true"), Some(true));

        drop(watch);
    });
}

#[test]
fn portal_missing_reports_none_and_exits_cleanly() {
    isolated("portal_missing_reports_none_and_exits_cleanly", Some("rt"), || {
        // Fresh isolated session bus has no org.freedesktop.portal.Desktop service.
        let watch = watch_reduced_motion();
        let initial = watch.rx().recv_timeout(Duration::from_secs(5)).expect("none on missing portal");
        assert_eq!(initial, None);
        drop(watch);
    });
}

#[test]
fn portal_missing_bus_reports_none() {
    if is_child() {
        let watch = watch_reduced_motion();
        let initial = watch.rx().recv_timeout(Duration::from_secs(5)).expect("none on missing bus");
        assert_eq!(initial, None);
        drop(watch);
        return;
    }
    let runtime = tempfile::tempdir().expect("temp runtime dir");
    child(without_bus(runtime.path()), "portal_missing_bus_reports_none");
}
