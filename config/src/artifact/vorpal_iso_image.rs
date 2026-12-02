use crate::artifact::vorpal::Vorpal;
use anyhow::Result;
use vorpal_sdk::{
    artifact::{
        iso_image::IsoImage, linux_firmware::LinuxFirmware, linux_vorpal_slim::LinuxVorpalSlim,
        systemd::Systemd,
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
        let vorpal = Vorpal::new().build(context).await?;
        let systemd = Systemd::new().build(context).await?;
        let firmware = LinuxFirmware::new()
            .with_paths(vec!["rtl_nic"])
            .build(context)
            .await?;

        let name = "vorpal-iso-image";

        IsoImage::new(name, &linux_vorpal_slim)
            .with_aliases(vec![&format!("{name}:latest")])
            .with_artifacts(vec![&vorpal])
            .with_systemd(&systemd)
            .with_firmware(&firmware)
            .build(context)
            .await
    }
}
