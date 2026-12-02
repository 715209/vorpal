use crate::{
    api::artifact::ArtifactSystem::{Aarch64Linux, X8664Linux},
    artifact::{
        bc::Bc, elfutils::Elfutils, flex::Flex, get_env_key, step, Artifact, ArtifactSource,
    },
    context::ConfigContext,
};
use anyhow::{bail, Result};
use indoc::formatdoc;

/// Artifact for a bootable Linux kernel, built from source.
#[derive(Default)]
pub struct LinuxKernel<'a> {
    bc: Option<&'a str>,
    config: Vec<&'a str>,
    elfutils: Option<&'a str>,
    flex: Option<&'a str>,
}

impl<'a> LinuxKernel<'a> {
    /// Creates a builder for the pinned Linux kernel release.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses an existing `bc` artifact instead of building one.
    #[must_use]
    pub fn with_bc(mut self, bc: &'a str) -> Self {
        self.bc = Some(bc);
        self
    }

    /// Uses an existing elfutils artifact instead of building one.
    #[must_use]
    pub fn with_elfutils(mut self, elfutils: &'a str) -> Self {
        self.elfutils = Some(elfutils);
        self
    }

    /// Uses an existing Flex artifact instead of building one.
    #[must_use]
    pub fn with_flex(mut self, flex: &'a str) -> Self {
        self.flex = Some(flex);
        self
    }

    /// Applies additional `CONFIG_*` assignments after the built-in settings.
    #[must_use]
    pub fn with_config(mut self, config: Vec<&'a str>) -> Self {
        self.config = config;
        self
    }

    /// Builds the Linux kernel artifact for the context's target system.
    ///
    /// # Errors
    ///
    /// Returns an error if a dependency, source, configuration override, or artifact fails.
    pub async fn build(self, context: &mut ConfigContext) -> Result<String> {
        let bc = match self.bc {
            Some(digest) => digest.to_string(),
            None => Bc::new().build(context).await?,
        };
        let elfutils = match self.elfutils {
            Some(digest) => digest.to_string(),
            None => Elfutils::new().build(context).await?,
        };
        let flex = match self.flex {
            Some(digest) => digest.to_string(),
            None => Flex::new().build(context).await?,
        };

        let (arch, kernel_image, serial_config, serial_console) = match context.get_system() {
            X8664Linux => (
                "x86",
                "arch/x86/boot/bzImage",
                "SERIAL_8250",
                "SERIAL_8250_CONSOLE",
            ),
            Aarch64Linux => (
                "arm64",
                "arch/arm64/boot/Image",
                "SERIAL_AMBA_PL011",
                "SERIAL_AMBA_PL011_CONSOLE",
            ),
            _ => anyhow::bail!("unsupported system for linux-kernel artifact"),
        };

        let (builtin_config_commands, override_commands) =
            kernel_config_commands(serial_config, serial_console, &self.config)?;

        let name = "linux-kernel";
        let version = "6.16.1";
        let source_name = "linux";
        let path = format!("https://sdk.vorpal.build/source/{source_name}-{version}.tar.xz");
        let source = ArtifactSource::new(source_name, &path).build();
        let elfutils_path = get_env_key(&elfutils);
        let script = formatdoc! {"
            mkdir -p \"$VORPAL_OUTPUT/boot\"
            pushd ./source/{source_name}/{source_name}-{version}

            make ARCH={arch} defconfig
            {builtin_config_commands}
            scripts/config --disable CONFIG_MODULE_SIG
            scripts/config --disable CONFIG_DEBUG_INFO_BTF
            scripts/config --set-str CONFIG_SYSTEM_TRUSTED_KEYS \"\"
            scripts/config --set-str CONFIG_SYSTEM_REVOCATION_KEYS \"\"
            {override_commands}
            make ARCH={arch} olddefconfig

            export PKG_CONFIG_PATH=\"{elfutils_path}/lib/pkgconfig\"
            make ARCH={arch} \
                HOSTCFLAGS=\"-I{elfutils_path}/include\" \
                HOSTLDFLAGS=\"-L{elfutils_path}/lib -Wl,-rpath,{elfutils_path}/lib\" \
                -j$(nproc)
            make ARCH={arch} modules_install \
                INSTALL_MOD_PATH=\"$VORPAL_OUTPUT\" \
                INSTALL_MOD_STRIP=1

            cp {kernel_image} \"$VORPAL_OUTPUT/boot/vmlinuz\"
            cp .config \"$VORPAL_OUTPUT/boot/config\"
            cp System.map \"$VORPAL_OUTPUT/boot/System.map\"",
        };
        let step_artifacts = vec![bc, elfutils, flex];
        let steps = vec![step::shell(context, &step_artifacts, &[], script, &[]).await?];

        Artifact::new(name, steps, vec![Aarch64Linux, X8664Linux])
            .with_aliases(vec![format!("{name}:{version}")])
            .with_sources(vec![source])
            .build(context)
            .await
    }
}

fn kernel_config_commands(
    serial_config: &str,
    serial_console: &str,
    overrides: &[&str],
) -> Result<(String, String)> {
    let config_options = [
        "BLK_DEV_INITRD",
        "RD_GZIP",
        "DEVTMPFS",
        "DEVTMPFS_MOUNT",
        "BLK_DEV_LOOP",
        "SQUASHFS",
        "SQUASHFS_XZ",
        "SQUASHFS_ZLIB",
        "OVERLAY_FS",
        "ISO9660_FS",
        "JOLIET",
        "ZISOFS",
        "BLK_DEV_SR",
        "ATA",
        "SATA_AHCI",
        "ATA_PIIX",
        "BLK_DEV_NVME",
        "USB_SUPPORT",
        "USB_XHCI_HCD",
        "USB_EHCI_HCD",
        "USB_STORAGE",
        "USB_UAS",
        "VIRTIO_PCI",
        "VIRTIO_BLK",
        "VIRTIO_NET",
        "SCSI_VIRTIO",
        "EFI",
        "EFI_STUB",
        "DRM_SIMPLEDRM",
        "FRAMEBUFFER_CONSOLE",
        serial_config,
        serial_console,
    ];
    let builtin_config_commands = config_options
        .iter()
        .map(|option| format!("scripts/config --enable CONFIG_{option}"))
        .collect::<Vec<_>>()
        .join("\n");
    let override_commands = overrides
        .iter()
        .map(|line| config_command(line))
        .collect::<Result<Vec<_>>>()?
        .join("\n");

    Ok((builtin_config_commands, override_commands))
}

fn config_command(config: &str) -> Result<String> {
    let Some((key, value)) = config.split_once('=') else {
        bail!("invalid kernel config override: {config:?}");
    };
    let Some(suffix) = key.strip_prefix("CONFIG_") else {
        bail!("kernel config override must start with CONFIG_: {config:?}");
    };
    if suffix.is_empty()
        || !suffix.chars().all(|character| {
            character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
        })
    {
        bail!("invalid kernel config symbol: {key:?}");
    }

    match value {
        "y" => Ok(format!("scripts/config --enable {key}")),
        "m" => Ok(format!("scripts/config --module {key}")),
        "n" => Ok(format!("scripts/config --disable {key}")),
        quoted if quoted.len() >= 2 && quoted.starts_with('"') && quoted.ends_with('"') => {
            let value = quoted[1..quoted.len() - 1].replace('\'', "'\\''");
            if value.contains('\n') || value.contains('\r') {
                bail!("kernel config string cannot contain a newline: {config:?}");
            }
            Ok(format!("scripts/config --set-str {key} '{value}'"))
        }
        _ => bail!("invalid kernel config value in override: {config:?}"),
    }
}
