use crate::artifact::vorpal::Vorpal;
use anyhow::Result;
use vorpal_sdk::{
    api::artifact::ArtifactSystem::{Aarch64Linux, X8664Linux},
    artifact::{
        bubblewrap::Bubblewrap, cpython::Cpython, dbus_broker::DbusBroker, dosfstools::Dosfstools,
        e2fsprogs::E2fsprogs, elfutils::Elfutils, expat::Expat, flex::Flex, iso_image::IsoImage,
        libcap::Libcap, libglvnd::Libglvnd, libxcrypt::Libxcrypt, linux_firmware::LinuxFirmware,
        linux_kernel::LinuxKernel, linux_pam::LinuxPam, linux_vorpal::LinuxVorpal,
        linux_vorpal_slim::LinuxVorpalSlim, mesa::Mesa, meson::Meson, ninja::Ninja,
        nvidia_driver::NvidiaDriver, pkg_config::PkgConfig, protoc::Protoc,
        rust_toolchain::RustToolchain, systemd::Systemd, util_linux_login::UtilLinuxLogin,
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
    #[expect(
        clippy::too_many_lines,
        reason = "ISO dependency and overlay ordering are configured in one build step"
    )]
    pub async fn build(self, context: &mut ConfigContext) -> Result<String> {
        let linux_vorpal_slim = LinuxVorpalSlim::new().build(context).await?;
        let linux_vorpal = LinuxVorpal::new().build(context).await?;
        let mut kernel_config = vec![
            "CONFIG_SND_HDA_INTEL=m",
            "CONFIG_SND_HDA_GENERIC=m",
            "CONFIG_SND_HDA_CODEC_REALTEK=m",
            "CONFIG_SND_HDA_CODEC_HDMI=m",
            "CONFIG_SND_USB_AUDIO=m",
            "CONFIG_DRM_AMDGPU=m",
            "CONFIG_DRM_AMD_DC=y",
            "CONFIG_CFG80211=m",
            "CONFIG_MAC80211=m",
            "CONFIG_ATH12K=m",
            "CONFIG_WLAN_VENDOR_ATH=y",
            "CONFIG_BT=m",
            "CONFIG_BT_HCIBTUSB=m",
            "CONFIG_BT_RFCOMM=m",
            "CONFIG_BT_BNEP=m",
            "CONFIG_BT_HIDP=m",
            "CONFIG_UHID=m",
            "CONFIG_VFIO=m",
            "CONFIG_VFIO_PCI=m",
            "CONFIG_VHOST_NET=m",
            "CONFIG_TUN=m",
            "CONFIG_VIRTUALIZATION=y",
            "CONFIG_MEMCG=y",
            "CONFIG_CGROUP_BPF=y",
            "CONFIG_BPF_SYSCALL=y",
            "CONFIG_CGROUP_DEVICE=y",
            "CONFIG_CGROUP_FREEZER=y",
            "CONFIG_CGROUP_SCHED=y",
            "CONFIG_BLK_CGROUP=y",
            "CONFIG_CPUSETS=y",
            "CONFIG_POSIX_MQUEUE=y",
            "CONFIG_VETH=m",
            "CONFIG_BRIDGE=m",
            "CONFIG_BRIDGE_NETFILTER=m",
            "CONFIG_MACVLAN=m",
            "CONFIG_IPVLAN=m",
            "CONFIG_VXLAN=m",
            "CONFIG_DUMMY=m",
            "CONFIG_WIREGUARD=m",
            "CONFIG_NF_TABLES=m",
            "CONFIG_NFT_NAT=m",
            "CONFIG_NFT_MASQ=m",
            "CONFIG_NFT_CT=m",
            "CONFIG_NF_NAT=m",
            "CONFIG_IP_NF_NAT=m",
            "CONFIG_IP_NF_TARGET_MASQUERADE=m",
            "CONFIG_NETFILTER_XT_MATCH_ADDRTYPE=m",
            "CONFIG_NETFILTER_XT_MATCH_CONNTRACK=m",
            "CONFIG_NETFILTER_XT_MARK=m",
            "CONFIG_NETFILTER_ADVANCED=y",
            "CONFIG_NF_TABLES_INET=y",
            "CONFIG_FUSE_FS=m",
            "CONFIG_INPUT_UINPUT=m",
            "CONFIG_HIDRAW=y",
            "CONFIG_USB_HID=y",
            "CONFIG_HID_LOGITECH=m",
            "CONFIG_HID_LOGITECH_DJ=m",
            "CONFIG_HID_LOGITECH_HIDPP=m",
            "CONFIG_LEDS_CLASS=y",
            "CONFIG_LEDS_CLASS_MULTICOLOR=m",
            "CONFIG_ZRAM=m",
            "CONFIG_NTFS3_FS=m",
            "CONFIG_EXFAT_FS=m",
            "CONFIG_BTRFS_FS=m",
            "CONFIG_XFS_FS=m",
            "CONFIG_NLS_UTF8=m",
            "CONFIG_NLS_ISO8859_1=m",
            "CONFIG_TCG_TPM=y",
            "CONFIG_TCG_CRB=m",
            "CONFIG_TCG_TIS=m",
            "CONFIG_SENSORS_NCT6775=m",
            "CONFIG_I2C_CHARDEV=m",
        ];
        match context.get_system() {
            X8664Linux => kernel_config.extend([
                "CONFIG_KVM=m",
                "CONFIG_KVM_AMD=m",
                "CONFIG_SENSORS_K10TEMP=m",
                "CONFIG_I2C_PIIX4=m",
            ]),
            Aarch64Linux => kernel_config.push("CONFIG_KVM=y"),
            _ => anyhow::bail!("unsupported system for Vorpal ISO image"),
        }
        let kernel = LinuxKernel::new()
            .with_config(kernel_config)
            .build(context)
            .await?;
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
        let libglvnd = Libglvnd::new()
            .with_cpython(&cpython)
            .with_meson(&meson)
            .with_ninja(&ninja)
            .with_pkg_config(&pkg_config)
            .build(context)
            .await?;
        let mesa = Mesa::new()
            .with_cpython(&cpython)
            .with_elfutils(&elfutils)
            .with_expat(&expat)
            .with_flex(&flex)
            .with_libglvnd(&libglvnd)
            .with_meson(&meson)
            .with_ninja(&ninja)
            .with_pkg_config(&pkg_config)
            .build(context)
            .await?;
        let nvidia_driver = match context.get_system() {
            X8664Linux => Some(NvidiaDriver::new(&kernel).build(context).await?),
            _ => None,
        };
        let firmware = LinuxFirmware::new()
            .with_paths(vec![
                "rtl_nic",
                "amdgpu",
                "ath12k/WCN7850",
                "qca",
                "amd-ucode",
            ])
            .build(context)
            .await?;

        let name = "vorpal-iso-image";
        let mut overlays = vec![
            linux_pam.as_str(),
            dbus_broker.as_str(),
            e2fsprogs.as_str(),
            dosfstools.as_str(),
            bubblewrap.as_str(),
            util_linux_login.as_str(),
            libglvnd.as_str(),
            mesa.as_str(),
        ];
        if let Some(nvidia_driver) = nvidia_driver.as_deref() {
            overlays.push(nvidia_driver);
        }

        IsoImage::new(name, &linux_vorpal_slim)
            .with_kernel(&kernel)
            .with_aliases(vec![&format!("{name}:latest")])
            .with_artifacts(vec![&vorpal, &git])
            .with_systemd(&systemd)
            .with_firmware(&firmware)
            .with_store_artifacts(vec![&linux_vorpal, &rust_toolchain, &protoc])
            .with_overlays(overlays)
            .build(context)
            .await
    }
}
