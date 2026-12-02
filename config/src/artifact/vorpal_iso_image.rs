use crate::artifact::vorpal::Vorpal;
use anyhow::Result;
use vorpal_sdk::{
    artifact::{
        bubblewrap::Bubblewrap, cpython::Cpython, dbus_broker::DbusBroker, dosfstools::Dosfstools,
        e2fsprogs::E2fsprogs, elfutils::Elfutils, expat::Expat, flex::Flex, iso_image::IsoImage,
        libcap::Libcap, libxcrypt::Libxcrypt, linux_firmware::LinuxFirmware, linux_pam::LinuxPam,
        linux_vorpal::LinuxVorpal, linux_vorpal_slim::LinuxVorpalSlim, mesa::Mesa, meson::Meson,
        ninja::Ninja, pkg_config::PkgConfig, protoc::Protoc, rust_toolchain::RustToolchain,
        systemd::Systemd, util_linux_login::UtilLinuxLogin,
    },
    context::ConfigContext,
};

/// Builds the repository's bootable Vorpal ISO image artifact.
#[derive(Default)]
pub struct VorpalIsoImage;

impl VorpalIsoImage {
    /// Creates a builder for the Vorpal ISO image.
    pub fn new() -> Self {
        Self
    }

    /// Builds and returns the ISO image artifact digest.
    ///
    /// # Errors
    ///
    /// Returns an error if a dependency or the ISO image fails to build.
    pub async fn build(self, context: &mut ConfigContext) -> Result<String> {
        let linux_vorpal_slim = LinuxVorpalSlim::new().build(context).await?;
        let linux_vorpal = LinuxVorpal::new().build(context).await?;
        let rust_toolchain = RustToolchain::new().build(context).await?;
        let protoc = Protoc::new().build(context).await?;
        let vorpal = Vorpal::new().build(context).await?;
        let git = vorpal_sdk::artifact::git::Git::new().build(context).await?;
        let cpython = Cpython::new().build(context).await?;
        let meson = Meson::new().with_cpython(&cpython).build(context).await?;
        let ninja = Ninja::new().build(context).await?;
        let pkg_config = PkgConfig::new().build(context).await?;
        let flex = Flex::new().build(context).await?;
        let elfutils = Elfutils::new().build(context).await?;
        let libxcrypt = Libxcrypt::new().build(context).await?;
        let libcap = Libcap::new().build(context).await?;
        let expat = Expat::new().build(context).await?;
        let linux_pam = LinuxPam::new()
            .with_cpython(&cpython)
            .with_meson(&meson)
            .with_ninja(&ninja)
            .with_pkg_config(&pkg_config)
            .with_libxcrypt(&libxcrypt)
            .build(context)
            .await?;
        let systemd = Systemd::new()
            .with_cpython(&cpython)
            .with_meson(&meson)
            .with_ninja(&ninja)
            .with_pkg_config(&pkg_config)
            .with_libcap(&libcap)
            .with_libxcrypt(&libxcrypt)
            .with_linux_pam(&linux_pam)
            .build(context)
            .await?;
        let dbus_broker = DbusBroker::new()
            .with_cpython(&cpython)
            .with_meson(&meson)
            .with_ninja(&ninja)
            .with_pkg_config(&pkg_config)
            .with_expat(&expat)
            .with_systemd(&systemd)
            .build(context)
            .await?;
        let e2fsprogs = E2fsprogs::new().build(context).await?;
        let dosfstools = Dosfstools::new().build(context).await?;
        let bubblewrap = Bubblewrap::new()
            .with_cpython(&cpython)
            .with_libcap(&libcap)
            .with_meson(&meson)
            .with_ninja(&ninja)
            .with_pkg_config(&pkg_config)
            .build(context)
            .await?;
        let util_linux_login = UtilLinuxLogin::new()
            .with_linux_pam(&linux_pam)
            .with_libxcrypt(&libxcrypt)
            .build(context)
            .await?;
        let mesa = Mesa::new()
            .with_cpython(&cpython)
            .with_elfutils(&elfutils)
            .with_expat(&expat)
            .with_flex(&flex)
            .with_meson(&meson)
            .with_ninja(&ninja)
            .with_pkg_config(&pkg_config)
            .build(context)
            .await?;
        let firmware = LinuxFirmware::new()
            .with_paths(vec!["rtl_nic"])
            .build(context)
            .await?;

        let name = "vorpal-iso-image";

        IsoImage::new(name, &linux_vorpal_slim)
            .with_aliases(vec![&format!("{name}:latest")])
            .with_artifacts(vec![&vorpal, &git])
            .with_systemd(&systemd)
            .with_firmware(&firmware)
            .with_store_artifacts(vec![&linux_vorpal, &rust_toolchain, &protoc])
            .with_overlays(vec![
                &linux_pam,
                &dbus_broker,
                &e2fsprogs,
                &dosfstools,
                &bubblewrap,
                &util_linux_login,
                &mesa,
            ])
            .build(context)
            .await
    }
}
