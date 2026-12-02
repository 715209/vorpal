use std::collections::BTreeSet;

use crate::{
    api::artifact::ArtifactSystem::{Aarch64Linux, X8664Linux},
    artifact::{
        bc::Bc, busybox::Busybox, elfutils::Elfutils, flex::Flex, get_env_key, grub::Grub,
        kmod::Kmod, linux_kernel::LinuxKernel, mtools::Mtools, rsync::Rsync,
        squashfs_tools::SquashfsTools, step, xorriso::Xorriso, Artifact,
    },
    context::ConfigContext,
};
use anyhow::{bail, Result};
use indoc::formatdoc;

/// Assembles a Vorpal rootfs and kernel into a hybrid BIOS and UEFI ISO image.
pub struct IsoImage<'a> {
    aliases: Vec<&'a str>,
    artifacts: Vec<&'a str>,
    busybox: Option<&'a str>,
    grub: Option<&'a str>,
    init: Option<&'a str>,
    kmod: Option<&'a str>,
    kernel: Option<&'a str>,
    mtools: Option<&'a str>,
    name: &'a str,
    rootfs: &'a str,
    rsync: Option<&'a str>,
    squashfs_tools: Option<&'a str>,
    systemd: Option<&'a str>,
    firmware: Option<&'a str>,
    overlays: Vec<&'a str>,
    store_artifacts: Vec<&'a str>,
    xorriso: Option<&'a str>,
}

impl<'a> IsoImage<'a> {
    /// Creates a builder for an ISO image named `name`, layered onto `rootfs`.
    #[must_use]
    pub fn new(name: &'a str, rootfs: &'a str) -> Self {
        Self {
            aliases: vec![],
            artifacts: vec![],
            busybox: None,
            grub: None,
            init: None,
            kmod: None,
            kernel: None,
            mtools: None,
            name,
            rootfs,
            rsync: None,
            squashfs_tools: None,
            systemd: None,
            firmware: None,
            overlays: vec![],
            store_artifacts: vec![],
            xorriso: None,
        }
    }

    /// Sets aliases to register alongside the built ISO image.
    #[must_use]
    pub fn with_aliases(mut self, aliases: Vec<&'a str>) -> Self {
        self.aliases = aliases;
        self
    }

    /// Sets artifact digests to include in the ISO root filesystem.
    #[must_use]
    pub fn with_artifacts(mut self, artifacts: Vec<&'a str>) -> Self {
        self.artifacts = artifacts;
        self
    }

    /// Uses an existing `BusyBox` artifact instead of building one.
    #[must_use]
    pub fn with_busybox(mut self, busybox: &'a str) -> Self {
        self.busybox = Some(busybox);
        self
    }

    /// Uses an existing GRUB artifact instead of building one.
    #[must_use]
    pub fn with_grub(mut self, grub: &'a str) -> Self {
        self.grub = Some(grub);
        self
    }

    /// Sets the absolute path of the PID 1 executable inside the image.
    #[must_use]
    pub fn with_init(mut self, init: &'a str) -> Self {
        self.init = Some(init);
        self
    }

    /// Uses systemd as PID 1 and configures its network services.
    #[must_use]
    pub fn with_systemd(mut self, systemd: &'a str) -> Self {
        self.systemd = Some(systemd);
        self
    }

    /// Adds a firmware overlay, regardless of the selected init mode.
    #[must_use]
    pub fn with_firmware(mut self, firmware: &'a str) -> Self {
        self.firmware = Some(firmware);
        self
    }

    /// Adds overlay artifacts after the systemd and firmware overlays.
    #[must_use]
    pub fn with_overlays(mut self, overlays: Vec<&'a str>) -> Self {
        self.overlays = overlays;
        self
    }

    /// Pre-loads these artifacts and their full dependency closure into the
    /// image's Vorpal store without linking their binaries.
    #[must_use]
    pub fn with_store_artifacts(mut self, artifacts: Vec<&'a str>) -> Self {
        self.store_artifacts = artifacts;
        self
    }

    /// Uses an existing Linux kernel artifact instead of building one.
    #[must_use]
    pub fn with_kernel(mut self, kernel: &'a str) -> Self {
        self.kernel = Some(kernel);
        self
    }

    /// Uses an existing mtools artifact instead of building one.
    #[must_use]
    pub fn with_mtools(mut self, mtools: &'a str) -> Self {
        self.mtools = Some(mtools);
        self
    }

    /// Uses an existing rsync artifact instead of building one.
    #[must_use]
    pub fn with_rsync(mut self, rsync: &'a str) -> Self {
        self.rsync = Some(rsync);
        self
    }

    /// Uses an existing kmod artifact instead of building one.
    #[must_use]
    pub fn with_kmod(mut self, kmod: &'a str) -> Self {
        self.kmod = Some(kmod);
        self
    }

    /// Uses an existing `SquashFS` tools artifact instead of building one.
    #[must_use]
    pub fn with_squashfs_tools(mut self, squashfs_tools: &'a str) -> Self {
        self.squashfs_tools = Some(squashfs_tools);
        self
    }

    /// Uses an existing xorriso artifact instead of building one.
    #[must_use]
    pub fn with_xorriso(mut self, xorriso: &'a str) -> Self {
        self.xorriso = Some(xorriso);
        self
    }

    /// Builds the ISO image artifact.
    ///
    /// # Errors
    ///
    /// Returns an error if the image name or init path is invalid, if a tool
    /// dependency fails to build, or if registering the image artifact fails.
    #[expect(
        clippy::too_many_lines,
        reason = "init-specific root filesystem setup belongs in one build script"
    )]
    pub async fn build(self, context: &mut ConfigContext) -> Result<String> {
        validate_name(self.name)?;
        if self
            .init
            .is_some_and(|init| !init.starts_with('/') || init.chars().any(char::is_control))
        {
            bail!("ISO image init path must be absolute and contain no control characters");
        }
        if self.systemd.is_some() && self.init.is_some() {
            bail!("ISO image cannot combine systemd with a custom init path");
        }

        let store_artifacts = collect_store_artifact_closure(&self.store_artifacts, |digest| {
            context.get_artifact(digest).map(|artifact| {
                artifact
                    .steps
                    .into_iter()
                    .flat_map(|step| step.artifacts)
                    .collect()
            })
        })?;

        let needs_flex = self.kernel.is_none() || self.grub.is_none();
        let flex = if needs_flex {
            Some(Flex::new().build(context).await?)
        } else {
            None
        };

        let kernel = build_kernel(self.kernel, flex.as_deref(), context).await?;

        let busybox = match self.busybox {
            Some(digest) => digest.to_string(),
            None => Busybox::new().build(context).await?,
        };

        let grub = build_grub(self.grub, flex.as_deref(), context).await?;

        let mtools = match self.mtools {
            Some(digest) => digest.to_string(),
            None => Mtools::new().build(context).await?,
        };
        let rsync = match self.rsync {
            Some(digest) => digest.to_string(),
            None => Rsync::new().build(context).await?,
        };
        let kmod = match self.kmod {
            Some(digest) => digest.to_string(),
            None => Kmod::new().build(context).await?,
        };
        let squashfs_tools = match self.squashfs_tools {
            Some(digest) => digest.to_string(),
            None => SquashfsTools::new().build(context).await?,
        };
        let xorriso = match self.xorriso {
            Some(digest) => digest.to_string(),
            None => Xorriso::new().build(context).await?,
        };
        let systemd = self.systemd.map(str::to_string);
        let firmware = self.firmware.map(str::to_string);
        let overlay_paths = self
            .overlays
            .iter()
            .map(|digest| get_env_key(digest))
            .collect::<Vec<_>>()
            .join(" ");

        let (serial, efi_platform, efi_binary, bios) = match context.get_system() {
            X8664Linux => ("ttyS0", "x86_64-efi", "BOOTX64.EFI", true),
            Aarch64Linux => ("ttyAMA0", "arm64-efi", "BOOTAA64.EFI", false),
            _ => bail!("unsupported system for iso-image artifact"),
        };
        let early_microcode_script = match context.get_system() {
            X8664Linux => formatdoc! {"
                if [ -n \"$FIRMWARE\" ] && [ -d \"$FIRMWARE/usr/lib/firmware/amd-ucode\" ]; then
                EARLY_UCODE_TREE=\"$PWD/early-microcode\"
                EARLY_UCODE_CPIO=\"$PWD/early-microcode.cpio\"
                mkdir -p \"$EARLY_UCODE_TREE/kernel/x86/microcode\"
                cat \"$FIRMWARE/usr/lib/firmware/amd-ucode\"/microcode_amd*.bin \
                    > \"$EARLY_UCODE_TREE/kernel/x86/microcode/AuthenticAMD.bin\"
                pushd \"$EARLY_UCODE_TREE\"
                find . | \"$BUSYBOX/bin/busybox\" cpio -o -H newc > \"$EARLY_UCODE_CPIO\"
                popd
                cat \"$EARLY_UCODE_CPIO\" \"$ISO/boot/initrd.img\" \
                    > \"$ISO/boot/initrd.img.with-microcode\"
                mv \"$ISO/boot/initrd.img.with-microcode\" \"$ISO/boot/initrd.img\"
                fi
            "},
            Aarch64Linux => String::new(),
            _ => bail!("unsupported system for iso-image artifact"),
        };
        let bios_mode = if bios { "enabled" } else { "disabled" };
        let artifacts_list = self.artifacts.join(" ");
        let store_artifacts_list = store_artifacts
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let init_path = shell_quote(self.init.unwrap_or("/sbin/init"));
        let init_mode = if systemd.is_some() {
            "systemd"
        } else if self.init.is_some() {
            "custom"
        } else {
            "busybox"
        };
        let installer_script = if systemd.is_some() {
            include_str!("vorpal-install.sh")
                .replace("{serial}", serial)
                .replace("{efi_binary}", efi_binary)
        } else {
            String::new()
        };
        let namespace = context.get_artifact_namespace();
        let busybox_path = get_env_key(&busybox);
        let grub_path = get_env_key(&grub);
        let kernel_path = get_env_key(&kernel);
        let kmod_path = get_env_key(&kmod);
        let mtools_path = get_env_key(&mtools);
        let rootfs_path = get_env_key(self.rootfs);
        let rsync_path = get_env_key(&rsync);
        let squashfs_tools_path = get_env_key(&squashfs_tools);
        let systemd_path = systemd.as_deref().map_or_else(String::new, get_env_key);
        let firmware_path = firmware.as_deref().map_or_else(String::new, get_env_key);
        let xorriso_path = get_env_key(&xorriso);

        let script = formatdoc! {"
            ARTIFACTS=\"{artifacts_list}\"
            STORE_ARTIFACTS=\"{store_artifacts_list}\"
            BUSYBOX=\"{busybox_path}\"
            GRUB=\"{grub_path}\"
            INIT_MODE=\"{init_mode}\"
            INIT_PATH={init_path}
            KERNEL=\"{kernel_path}\"
            KMOD=\"{kmod_path}\"
            MTOOLS=\"{mtools_path}\"
            NAME=\"{name}\"
            ROOTFS=\"{rootfs_path}\"
            RSYNC=\"{rsync_path}\"
            SQUASHFS_TOOLS=\"{squashfs_tools_path}\"
            SYSTEMD=\"{systemd_path}\"
            FIRMWARE=\"{firmware_path}\"
            OVERLAYS=\"{overlay_paths}\"
            XORRISO=\"{xorriso_path}\"
            STORE_PREFIX=var/lib/vorpal/store/artifact/output/{namespace}
            ROOT=\"$PWD/rootfs\"
            ISO=\"$PWD/iso\"
            INITRAMFS=\"$PWD/initramfs\"

            mkdir -p \"$ROOT\" \"$ISO/boot/grub\" \"$ISO/vorpal\"

            for artifact in $ARTIFACTS; do
                SOURCE_DIR=\"/$STORE_PREFIX/$artifact\"
                TARGET_PATH=\"$STORE_PREFIX/$artifact\"
                mkdir -p \"$ROOT/$TARGET_PATH\"
                echo \"Copying artifact layer $artifact...\"
                \"$RSYNC/bin/rsync\" -aW \"$SOURCE_DIR/\" \"$ROOT/$TARGET_PATH\"

                if [ -d \"$SOURCE_DIR/bin\" ]; then
                    mkdir -p \"$ROOT/usr/local/bin\"
                    for bin_file in \"$SOURCE_DIR\"/bin/*; do
                        if [ -f \"$bin_file\" ]; then
                            bin_name=$(basename \"$bin_file\")
                            ln -sf \"/$TARGET_PATH/bin/$bin_name\" \"$ROOT/usr/local/bin/$bin_name\"
                            echo \"Symlinked $bin_name to /usr/local/bin\"
                        fi
                    done
                fi
            done

            echo \"Copying Vorpal operating system files...\"
            \"$RSYNC/bin/rsync\" -aW \"$ROOTFS/\" \"$ROOT\"
            echo \"Copied Vorpal operating system files\"

            if [ -n \"$SYSTEMD\" ]; then
                \"$RSYNC/bin/rsync\" -aWK \"$SYSTEMD/\" \"$ROOT/\"
            fi
            if [ -n \"$FIRMWARE\" ]; then
                \"$RSYNC/bin/rsync\" -aWK \"$FIRMWARE/\" \"$ROOT/\"
            fi
            for overlay in $OVERLAYS; do
                \"$RSYNC/bin/rsync\" -aWK \"$overlay/\" \"$ROOT/\"
            done

            for artifact in $STORE_ARTIFACTS; do
                SOURCE_DIR=\"/$STORE_PREFIX/$artifact\"
                TARGET_PATH=\"$STORE_PREFIX/$artifact\"
                mkdir -p \"$ROOT/$TARGET_PATH\"
                echo \"Copying Vorpal store artifact $artifact...\"
                \"$RSYNC/bin/rsync\" -aW \"$SOURCE_DIR/\" \"$ROOT/$TARGET_PATH\"
            done

            if [ -d \"$KERNEL/lib/modules\" ]; then
                mkdir -p \"$ROOT/lib/modules\"
                \"$RSYNC/bin/rsync\" -aW \"$KERNEL/lib/modules/\" \"$ROOT/lib/modules/\"
            fi
            for modules_path in \"$ROOT/lib/modules/\"*; do
                [ -d \"$modules_path\" ] || continue
                release=$(basename \"$modules_path\")
                LD_LIBRARY_PATH=\"$KMOD/lib\" \"$KMOD/sbin/depmod\" -b \"$ROOT\" \"$release\"
                if ! depmod_output=$(LD_LIBRARY_PATH=\"$KMOD/lib\" \"$KMOD/sbin/depmod\" -e -F \"$KERNEL/boot/System.map\" -b \"$ROOT\" \"$release\" 2>&1); then
                    printf '%s\\n' \"$depmod_output\" >&2
                    echo \"depmod symbol validation failed for $release\" >&2
                    exit 1
                fi
                if printf '%s\\n' \"$depmod_output\" | grep -Fq 'needs unknown symbol'; then
                    printf '%s\\n' \"$depmod_output\" >&2
                    echo \"depmod found unknown symbols for $release\" >&2
                    exit 1
                fi
            done

            mkdir -p \"$ROOT/dev\" \"$ROOT/proc\" \"$ROOT/sys\" \"$ROOT/run\" \
                \"$ROOT/tmp\" \"$ROOT/root\" \"$ROOT/mnt\" \"$ROOT/home\"
            chmod 1777 \"$ROOT/tmp\"

            if [ \"$INIT_MODE\" = \"busybox\" ]; then
                BUSYBOX_DIGEST=$(basename \"$BUSYBOX\")
                BUSYBOX_TARGET=\"$STORE_PREFIX/$BUSYBOX_DIGEST\"
                mkdir -p \"$ROOT/$BUSYBOX_TARGET\"
                \"$RSYNC/bin/rsync\" -aW \"$BUSYBOX/\" \"$ROOT/$BUSYBOX_TARGET\"
                mkdir -p \"$ROOT/sbin\" \"$ROOT/usr/local/bin\" \"$ROOT/etc/init.d\"
                ln -sfn \"/$BUSYBOX_TARGET/bin/busybox\" \"$ROOT/sbin/init\"
                ln -sfn \"/$BUSYBOX_TARGET/bin/busybox\" \"$ROOT/usr/local/bin/busybox\"

                cat > \"$ROOT/etc/inittab\" <<'EOF'
            ::sysinit:/etc/init.d/rcS
            tty1::respawn:/usr/local/bin/busybox getty -n -l /usr/local/sbin/vorpal-login 38400 tty1
            {serial}::respawn:/usr/local/bin/busybox getty -n -l /usr/local/sbin/vorpal-login -L 115200 {serial} vt100
            ::ctrlaltdel:/usr/local/bin/busybox reboot
            ::shutdown:/usr/local/bin/busybox umount -a -r
            EOF

                cat > \"$ROOT/etc/init.d/rcS\" <<'EOF'
            #!/bin/sh
            mount -t proc proc /proc 2>/dev/null || :
            mount -t sysfs sysfs /sys 2>/dev/null || :
            mount -t tmpfs tmpfs /run 2>/dev/null || :
            mount -t tmpfs -o mode=1777 tmpfs /tmp 2>/dev/null || :
            hostname vorpal
            export PATH=/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin
            echo \"vorpal-iso: booted\" > /dev/console
            EOF
                chmod +x \"$ROOT/etc/init.d/rcS\"
            fi
            if [ \"$INIT_MODE\" = \"systemd\" ]; then
                mkdir -p \"$ROOT/etc/systemd/network\" \
                    \"$ROOT/etc/systemd/system/getty@.service.d\" \
                    \"$ROOT/etc/systemd/system/serial-getty@.service.d\" \
                    \"$ROOT/etc/systemd/system\" \"$ROOT/etc/systemd/user\" \
                    \"$ROOT/etc/pam.d\" \"$ROOT/etc/tmpfiles.d\"
                if ! grep -q '^vorpal:' \"$ROOT/etc/passwd\"; then
                    printf 'vorpal:x:1000:1000:Vorpal User:/home/vorpal:/bin/bash\\n' \
                        >> \"$ROOT/etc/passwd\"
                fi
                if ! grep -q '^vorpal:' \"$ROOT/etc/group\"; then
                    printf 'vorpal:x:1000:\\n' >> \"$ROOT/etc/group\"
                fi
                if ! grep -q '^render:' \"$ROOT/etc/group\"; then
                    printf 'render:x:105:\\n' >> \"$ROOT/etc/group\"
                fi
                for group in video audio input render; do
                    if grep -q \"^$group:\" \"$ROOT/etc/group\"; then
                        awk -F: -v group=\"$group\" '
                            BEGIN {{ OFS = \":\" }}
                            $1 == group && index(\",\" $4 \",\", \",vorpal,\") == 0 {{
                                $4 = $4 == \"\" ? \"vorpal\" : $4 \",vorpal\"
                            }}
                            {{ print }}
                        ' \"$ROOT/etc/group\" > \"$ROOT/etc/group.tmp\"
                        mv \"$ROOT/etc/group.tmp\" \"$ROOT/etc/group\"
                    fi
                done
                if [ ! -e \"$ROOT/etc/shadow\" ]; then
                    printf 'root::1::::::\\nvorpal::1::::::\\n' > \"$ROOT/etc/shadow\"
                    chmod 0600 \"$ROOT/etc/shadow\"
                fi
                cat > \"$ROOT/etc/tmpfiles.d/vorpal-home.conf\" <<'EOF'
            d /home/vorpal 0700 vorpal vorpal -
            EOF
                cat > \"$ROOT/etc/pam.d/login\" <<'EOF'
            auth required pam_unix.so nullok
            account required pam_unix.so
            password required pam_unix.so nullok yescrypt
            session required pam_loginuid.so
            session optional pam_keyinit.so force revoke
            session required pam_unix.so
            session optional pam_umask.so silent
            session optional pam_systemd.so
            EOF
                cat > \"$ROOT/etc/pam.d/other\" <<'EOF'
            auth required pam_deny.so
            account required pam_deny.so
            password required pam_deny.so
            session required pam_deny.so
            EOF
                for pam_file in su su-l; do
                    cat > \"$ROOT/etc/pam.d/$pam_file\" <<'EOF'
            auth sufficient pam_rootok.so
            auth required pam_unix.so nullok
            account required pam_unix.so
            session required pam_unix.so
            EOF
                done
                for pam_file in runuser runuser-l; do
                    cat > \"$ROOT/etc/pam.d/$pam_file\" <<'EOF'
            auth sufficient pam_rootok.so
            session required pam_unix.so
            EOF
                done
                ln -sfn /usr/lib/systemd/systemd \"$ROOT/sbin/init\"
                cat > \"$ROOT/etc/os-release\" <<'EOF'
            NAME=\"Vorpal Linux\"
            ID=vorpal
            PRETTY_NAME=\"Vorpal Linux\"
            EOF
                printf 'vorpal\\n' > \"$ROOT/etc/hostname\"
                : > \"$ROOT/etc/machine-id\"
                cat > \"$ROOT/etc/systemd/network/20-ethernet.network\" <<'EOF'
            [Match]
            Type=ether
            Kind=!*

            [Network]
            DHCP=yes
            EOF
                rm -f \"$ROOT/etc/resolv.conf\"
                ln -s ../run/systemd/resolve/stub-resolv.conf \"$ROOT/etc/resolv.conf\"
                test -x \"$ROOT/usr/sbin/agetty\"
                cat > \"$ROOT/etc/systemd/system/getty@.service.d/autologin.conf\" <<'EOF'
            [Service]
            ExecStart=
            ExecStart=-/usr/sbin/agetty --autologin vorpal --noclear %I $TERM
            EOF
                cat > \"$ROOT/etc/systemd/system/serial-getty@.service.d/autologin.conf\" <<'EOF'
            [Service]
            ExecCondition=/bin/sh -c 'exec stty -F /dev/%I >/dev/null 2>&1'
            ExecStart=
            ExecStart=-/usr/sbin/agetty -n -l /usr/local/sbin/vorpal-login --keep-baud 115200,57600,38400,9600 %I $TERM
            EOF
                cat > \"$ROOT/etc/systemd/system/vorpal-booted.service\" <<'EOF'
            [Unit]
            Description=Vorpal ISO boot marker
            After=basic.target

            [Service]
            Type=oneshot
            ExecStart=/bin/echo \"vorpal-iso: booted\"
            StandardOutput=journal+console

            [Install]
            WantedBy=multi-user.target
            EOF
                cat > \"$ROOT/etc/systemd/system/vorpal-autologin@.service\" <<'EOF'
            [Unit]
            Description=Vorpal autologin session on %I
            After=systemd-user-sessions.service systemd-logind.service getty-pre.target
            Conflicts=getty@%i.service

            [Service]
            User=vorpal
            PAMName=login
            WorkingDirectory=~
            TTYPath=/dev/%I
            TTYReset=yes
            TTYVHangup=yes
            TTYVTDisallocate=yes
            StandardInput=tty
            StandardOutput=tty
            StandardError=tty
            Environment=TERM=linux
            UtmpIdentifier=%I
            UtmpMode=user
            ExecStart=/bin/bash -l
            Restart=always

            [Install]
            WantedBy=graphical.target multi-user.target
            EOF
                if [ -L \"$ROOT/usr/local/bin/vorpal\" ]; then
                    cat > \"$ROOT/etc/systemd/system/vorpal.service\" <<'EOF'
            [Unit]
            Description=Vorpal Build System Services
            After=network.target

            [Service]
            Type=simple
            User=vorpal
            StateDirectory=vorpal
            Environment=PATH=/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin
            ExecStartPre=/usr/local/bin/vorpal system keys generate
            ExecStart=/usr/local/bin/vorpal system services start --services agent,registry,worker
            Restart=on-failure
            RestartSec=5

            [Install]
            WantedBy=multi-user.target
            EOF
                fi
                mkdir -p \"$ROOT/usr/local/sbin\"
                cat > \"$ROOT/usr/local/sbin/vorpal-install\" <<'INSTALLER_EOF'
            {installer_script}
            INSTALLER_EOF
                chmod 0755 \"$ROOT/usr/local/sbin/vorpal-install\"
                if [ -d \"$ROOT/bin\" ] && [ ! -L \"$ROOT/bin\" ]; then
                    ln -sfn /usr/bin/login \"$ROOT/bin/login\"
                fi
                if [ -f \"$ROOT/usr/bin/su\" ]; then
                    chmod 4755 \"$ROOT/usr/bin/su\"
                fi

                set -- systemd-networkd.service systemd-resolved.service systemd-timesyncd.service \
                    dbus-broker.service vorpal-booted.service vorpal-autologin@tty1.service \
                    serial-getty@{serial}.service
                if [ -f \"$ROOT/etc/systemd/system/vorpal.service\" ]; then
                    set -- \"$@\" vorpal.service
                fi
                if ! LD_LIBRARY_PATH=\"$SYSTEMD/usr/lib/systemd:$SYSTEMD/usr/lib\" \
                    \"$SYSTEMD/usr/bin/systemctl\" --root=\"$ROOT\" enable \"$@\" \
                    || ! LD_LIBRARY_PATH=\"$SYSTEMD/usr/lib/systemd:$SYSTEMD/usr/lib\" \
                    \"$SYSTEMD/usr/bin/systemctl\" --root=\"$ROOT\" --global enable \
                    dbus-broker.service \
                    || ! LD_LIBRARY_PATH=\"$SYSTEMD/usr/lib/systemd:$SYSTEMD/usr/lib\" \
                    \"$SYSTEMD/usr/bin/systemctl\" --root=\"$ROOT\" set-default multi-user.target; then
                    echo \"systemctl --root failed; enabling systemd units manually\" >&2
                    wants=\"$ROOT/etc/systemd/system/multi-user.target.wants\"
                    mkdir -p \"$wants\"
                    for unit in systemd-networkd.service systemd-resolved.service systemd-timesyncd.service; do
                        ln -sfn \"/usr/lib/systemd/system/$unit\" \"$wants/$unit\"
                    done
                    ln -sfn /etc/systemd/system/vorpal-booted.service \"$wants/vorpal-booted.service\"
                    ln -sfn /etc/systemd/system/vorpal-autologin@.service \
                        \"$wants/vorpal-autologin@tty1.service\"
                    ln -sfn /usr/lib/systemd/system/serial-getty@.service \
                        \"$wants/serial-getty@{serial}.service\"
                    if [ -f \"$ROOT/etc/systemd/system/vorpal.service\" ]; then
                        ln -sfn /etc/systemd/system/vorpal.service \"$wants/vorpal.service\"
                    fi
                    ln -sfn /usr/lib/systemd/system/dbus-broker.service \
                        \"$ROOT/etc/systemd/system/dbus.service\"
                    ln -sfn /usr/lib/systemd/user/dbus-broker.service \
                        \"$ROOT/etc/systemd/user/dbus.service\"
                    ln -sfn /usr/lib/systemd/system/multi-user.target \
                        \"$ROOT/etc/systemd/system/default.target\"
                fi
                hwdb_library_path=\"$SYSTEMD/usr/lib/systemd:$SYSTEMD/usr/lib\"
                for overlay in $OVERLAYS; do
                    hwdb_library_path=\"$hwdb_library_path:$overlay/usr/lib:$overlay/lib\"
                done
                if ! LD_LIBRARY_PATH=\"$hwdb_library_path\" \
                    \"$SYSTEMD/usr/bin/systemd-hwdb\" --root=\"$ROOT\" update; then
                    echo \"systemd-hwdb update failed\" >&2
                    exit 1
                fi
                if [ ! -f \"$ROOT/etc/udev/hwdb.bin\" ] && [ ! -f \"$ROOT/usr/lib/udev/hwdb.bin\" ]; then
                    echo \"systemd-hwdb did not create $ROOT/etc/udev/hwdb.bin or $ROOT/usr/lib/udev/hwdb.bin\" >&2
                    exit 1
                fi
            fi
            if [ -d \"$ROOT/etc/ld.so.conf.d\" ]; then
                if [ ! -f \"$ROOT/etc/ld.so.conf\" ] || ! grep -q 'ld.so.conf.d' \"$ROOT/etc/ld.so.conf\"; then
                    printf 'include /etc/ld.so.conf.d/*.conf\\n' >> \"$ROOT/etc/ld.so.conf\"
                fi
            fi
            if command -v ldconfig >/dev/null 2>&1; then
                ldconfig -r \"$ROOT\" || true
            fi
            CA_BUNDLE=\"$ROOT/etc/ssl/certs/ca-certificates.crt\"
            if [ -f \"$CA_BUNDLE\" ]; then
                ln -sfn certs/ca-certificates.crt \"$ROOT/etc/ssl/cert.pem\"
                awk -v dir=\"$ROOT/etc/ssl/certs\" '
                    /BEGIN CERTIFICATE/ {{ n++; file = sprintf(\"%s/vorpal-ca-%04d.pem\", dir, n) }}
                    file {{ print > file }}
                    /END CERTIFICATE/ {{ close(file); file = \"\" }}
                ' \"$CA_BUNDLE\"
                for cert in \"$ROOT\"/etc/ssl/certs/vorpal-ca-*.pem; do
                    hash=$(openssl x509 -hash -noout -in \"$cert\")
                    index=0
                    while [ -e \"$ROOT/etc/ssl/certs/$hash.$index\" ]; do
                        index=$((index + 1))
                    done
                    ln -s \"$(basename \"$cert\")\" \"$ROOT/etc/ssl/certs/$hash.$index\"
                done
            fi
            mkdir -p \"$ROOT/usr/local/sbin\"
            cat > \"$ROOT/usr/local/sbin/vorpal-login\" <<'EOF'
            #!/bin/bash
            export HOME=/root
            export PATH=/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin
            cd /root
            exec /bin/bash -l
            EOF
            chmod +x \"$ROOT/usr/local/sbin/vorpal-login\"
            cat >> \"$ROOT/etc/profile\" <<'EOF'
            export PATH=/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin
            if [ -n \"${{HOME:-}}\" ]; then
                case \":$PATH:\" in
                    *\":$HOME/.local/bin:\"*) ;;
                    *) export PATH=\"$HOME/.local/bin:$PATH\" ;;
                esac
            fi
            EOF
            if [ -d \"$ROOT/usr/lib/opengl-driver\" ]; then
                cat >> \"$ROOT/etc/profile\" <<'EOF'
            export LIBGL_DRIVERS_PATH=/run/opengl-driver/lib/dri
            export GBM_BACKENDS_PATH=/run/opengl-driver/lib/gbm
            EOF
            fi

            mkdir -p \"$INITRAMFS/bin\" \"$INITRAMFS/dev\" \"$INITRAMFS/proc\" \
                \"$INITRAMFS/sys\" \"$INITRAMFS/mnt/iso\" \"$INITRAMFS/mnt/squash\" \
                \"$INITRAMFS/mnt/rw\" \"$INITRAMFS/mnt/root\"
            cp \"$BUSYBOX/bin/busybox\" \"$INITRAMFS/bin/busybox\"
            chmod +x \"$INITRAMFS/bin/busybox\"
            cat > \"$INITRAMFS/init\" <<'EOF'
            #!/bin/busybox sh
            PATH=/bin
            export PATH
            /bin/busybox --install -s /bin

            rescue() {{
                echo \"vorpal-iso: $1\" > /dev/console
                exec sh </dev/console >/dev/console 2>&1
            }}

            mount -t proc proc /proc 2>/dev/null || :
            grep -qs ' /proc ' /proc/mounts || rescue \"could not mount proc\"
            mount -t sysfs sysfs /sys 2>/dev/null || :
            grep -qs ' /sys ' /proc/mounts || rescue \"could not mount sysfs\"
            mount -t devtmpfs devtmpfs /dev 2>/dev/null || :
            grep -qs ' /dev ' /proc/mounts || rescue \"could not mount devtmpfs\"

            INIT_PATH={init_path}
            ROOT_SPEC=
            ROOTFSTYPE=ext4
            RW_SIZE=75%
            for cmdline_arg in $(cat /proc/cmdline); do
                case \"$cmdline_arg\" in
                    root=*) ROOT_SPEC=${{cmdline_arg#root=}} ;;
                    rootfstype=*) ROOTFSTYPE=${{cmdline_arg#rootfstype=}} ;;
                    vorpal.rw_size=*) RW_SIZE=${{cmdline_arg#vorpal.rw_size=}} ;;
                esac
            done
            if [ -n \"$ROOT_SPEC\" ]; then
                root_device=
                attempt=0
                while [ \"$attempt\" -lt 30 ]; do
                    root_device=$(findfs \"$ROOT_SPEC\" 2>/dev/null || :)
                    [ -n \"$root_device\" ] && break
                    attempt=$((attempt + 1))
                    sleep 1
                done
                [ -n \"$root_device\" ] || rescue \"could not find root device $ROOT_SPEC\"
                mount -t \"$ROOTFSTYPE\" -o rw \"$root_device\" /mnt/root \
                    || rescue \"could not mount root device $ROOT_SPEC\"
                mount --move /dev /mnt/root/dev \
                    || rescue \"could not move /dev into the new root\"
                umount /proc || rescue \"could not unmount proc\"
                umount /sys || rescue \"could not unmount sysfs\"
                exec switch_root /mnt/root \"$INIT_PATH\"
                rescue \"switch_root failed\"
            fi

            found_iso=
            attempt=0
            while [ \"$attempt\" -lt 30 ]; do
                for device in /dev/sr* /dev/sd* /dev/vd* /dev/nvme*n*; do
                    [ -b \"$device\" ] || continue
                    if mount -t iso9660 -o ro \"$device\" /mnt/iso 2>/dev/null; then
                        if [ -f /mnt/iso/vorpal/rootfs.squashfs ]; then
                            found_iso=1
                            break
                        fi
                        umount /mnt/iso
                    fi
                done
                [ -n \"$found_iso\" ] && break
                attempt=$((attempt + 1))
                sleep 1
            done
            [ -n \"$found_iso\" ] || rescue \"could not find the Vorpal ISO filesystem\"

            mount -t squashfs -o loop,ro /mnt/iso/vorpal/rootfs.squashfs /mnt/squash \
                || rescue \"could not mount the SquashFS root\"
            mount -t tmpfs -o \"size=$RW_SIZE\" tmpfs /mnt/rw || rescue \"could not mount the writable overlay\"
            mkdir -p /mnt/rw/upper /mnt/rw/work
            mount -t overlay overlay -o lowerdir=/mnt/squash,upperdir=/mnt/rw/upper,workdir=/mnt/rw/work /mnt/root \
                || rescue \"could not mount the overlay root\"
            mount --move /dev /mnt/root/dev || rescue \"could not move /dev into the new root\"
            umount /proc
            umount /sys
            exec switch_root /mnt/root \"$INIT_PATH\"
            rescue \"switch_root failed\"
            EOF
            chmod +x \"$INITRAMFS/init\"

            pushd \"$INITRAMFS\"
            find . | \"$BUSYBOX/bin/busybox\" cpio -o -H newc | gzip -9 > \"$ISO/boot/initrd.img\"
            popd
            {early_microcode_script}

            cp \"$KERNEL/boot/vmlinuz\" \"$ISO/boot/vmlinuz\"
            cat > \"$ISO/boot/grub/grub.cfg\" <<'EOF'
            set timeout=3
            set default=0
            menuentry \"Vorpal Linux\" {{
                linux /boot/vmlinuz quiet console=tty0 console={serial},115200
                initrd /boot/initrd.img
            }}
            EOF

            mkdir -p \"$VORPAL_OUTPUT\"
            cat > \"$PWD/grub-early.cfg\" <<'EOF'
            search --no-floppy --set=root --file /vorpal/rootfs.squashfs
            set prefix=($root)/boot/grub
            configfile ($root)/boot/grub/grub.cfg
            EOF
            GRUB_MODULES=\"all_video configfile echo fat iso9660 linux normal part_gpt part_msdos search search_fs_file test\"

            mkdir -p \"$ISO/boot/grub/{efi_platform}\"
            cp \"$GRUB/lib/grub/{efi_platform}\"/*.mod \"$GRUB/lib/grub/{efi_platform}\"/*.lst \"$ISO/boot/grub/{efi_platform}/\"
            \"$GRUB/bin/grub-mkimage\" \\
                -d \"$GRUB/lib/grub/{efi_platform}\" \\
                -O {efi_platform} \\
                -p /boot/grub \\
                -c \"$PWD/grub-early.cfg\" \\
                -o \"$PWD/{efi_binary}\" \\
                $GRUB_MODULES

            if [ \"$INIT_MODE\" = \"systemd\" ]; then
                mkdir -p \"$ROOT/usr/lib/vorpal-install\"
                cp \"$ISO/boot/vmlinuz\" \"$ROOT/usr/lib/vorpal-install/vmlinuz\"
                cp \"$ISO/boot/initrd.img\" \"$ROOT/usr/lib/vorpal-install/initrd.img\"
                cat > \"$PWD/disk-early.cfg\" <<'EOF'
            search --no-floppy --set=root --file /EFI/vorpal/grub.cfg
            set prefix=($root)/EFI/vorpal
            configfile ($root)/EFI/vorpal/grub.cfg
            EOF
                \"$GRUB/bin/grub-mkimage\" \\
                    -d \"$GRUB/lib/grub/{efi_platform}\" \\
                    -O {efi_platform} \\
                    -p /EFI/vorpal \\
                    -c \"$PWD/disk-early.cfg\" \\
                    -o \"$ROOT/usr/lib/vorpal-install/{efi_binary}\" \\
                    $GRUB_MODULES
            fi

            EFI_IMG=\"$PWD/efiboot.img\"
            rm -f \"$EFI_IMG\"
            truncate -s 8M \"$EFI_IMG\"
            export MTOOLS_SKIP_CHECK=1
            \"$MTOOLS/bin/mformat\" -i \"$EFI_IMG\" -t 256 -h 2 -s 32 ::
            \"$MTOOLS/bin/mmd\" -i \"$EFI_IMG\" ::/EFI ::/EFI/BOOT
            \"$MTOOLS/bin/mcopy\" -i \"$EFI_IMG\" \"$PWD/{efi_binary}\" ::/EFI/BOOT/{efi_binary}

            \"$SQUASHFS_TOOLS/bin/mksquashfs\" \"$ROOT\" \"$ISO/vorpal/rootfs.squashfs\" \
                -comp xz -noappend -all-root -no-xattrs

            if [ \"{bios_mode}\" = \"enabled\" ]; then
                mkdir -p \"$ISO/boot/grub/i386-pc\"
                cp \"$GRUB/lib/grub/i386-pc\"/*.mod \"$GRUB/lib/grub/i386-pc\"/*.lst \"$ISO/boot/grub/i386-pc/\"
                \"$GRUB/bin/grub-mkimage\" \\
                    -d \"$GRUB/lib/grub/i386-pc\" \\
                    -O i386-pc-eltorito \\
                    -p /boot/grub \\
                    -c \"$PWD/grub-early.cfg\" \\
                    -o \"$ISO/boot/grub/bios.img\" \\
                    biosdisk $GRUB_MODULES

                \"$XORRISO/bin/xorriso\" -as mkisofs \\
                    -iso-level 3 -full-iso9660-filenames -joliet -rational-rock \\
                    -volid VORPAL \\
                    --grub2-mbr \"$GRUB/lib/grub/i386-pc/boot_hybrid.img\" \\
                    -partition_offset 16 \\
                    --mbr-force-bootable \\
                    -append_partition 2 0xef \"$EFI_IMG\" \\
                    -appended_part_as_gpt \\
                    -c boot/boot.cat \\
                    -b boot/grub/bios.img -no-emul-boot -boot-load-size 4 -boot-info-table --grub2-boot-info \\
                    -eltorito-alt-boot \\
                    -e --interval:appended_partition_2:all:: -no-emul-boot \\
                    -o \"$VORPAL_OUTPUT/$NAME.iso\" \\
                    \"$ISO\"
            else
                \"$XORRISO/bin/xorriso\" -as mkisofs \\
                    -iso-level 3 -full-iso9660-filenames -joliet -rational-rock \\
                    -volid VORPAL \\
                    -append_partition 2 0xef \"$EFI_IMG\" \\
                    -appended_part_as_gpt \\
                    -c boot/boot.cat \\
                    -e --interval:appended_partition_2:all:: -no-emul-boot \\
                    -o \"$VORPAL_OUTPUT/$NAME.iso\" \\
                    \"$ISO\"
            fi
            echo \"Created ISO image $VORPAL_OUTPUT/$NAME.iso\"",
            artifacts_list = artifacts_list,
            bios_mode = bios_mode,
            busybox_path = busybox_path,
            efi_binary = efi_binary,
            efi_platform = efi_platform,
            grub_path = grub_path,
            init_mode = init_mode,
            init_path = init_path,
            kernel_path = kernel_path,
            kmod_path = kmod_path,
            mtools_path = mtools_path,
            name = self.name,
            namespace = namespace,
            rootfs_path = rootfs_path,
            rsync_path = rsync_path,
            serial = serial,
            squashfs_tools_path = squashfs_tools_path,
            systemd_path = systemd_path,
            firmware_path = firmware_path,
            overlay_paths = overlay_paths,
            xorriso_path = xorriso_path,
            installer_script = installer_script,
        };

        let mut step_artifacts = vec![
            busybox,
            grub,
            mtools,
            rsync,
            kmod,
            squashfs_tools,
            xorriso,
            kernel,
            self.rootfs.to_string(),
        ];
        step_artifacts.extend(self.artifacts.iter().map(std::string::ToString::to_string));
        step_artifacts.extend(systemd);
        step_artifacts.extend(firmware);
        step_artifacts.extend(self.overlays.iter().map(std::string::ToString::to_string));
        step_artifacts.extend(store_artifacts);
        let step = step::shell(context, &step_artifacts, &[], script, &[]).await?;

        Artifact::new(self.name, vec![step], vec![Aarch64Linux, X8664Linux])
            .with_aliases(self.aliases.into_iter().map(String::from).collect())
            .build(context)
            .await
    }
}

fn collect_store_artifact_closure(
    roots: &[&str],
    mut get_dependencies: impl FnMut(&str) -> Option<Vec<String>>,
) -> Result<BTreeSet<String>> {
    fn visit<F>(
        digest: &str,
        artifacts: &mut BTreeSet<String>,
        get_dependencies: &mut F,
    ) -> Result<()>
    where
        F: FnMut(&str) -> Option<Vec<String>>,
    {
        if !artifacts.insert(digest.to_string()) {
            return Ok(());
        }

        let dependencies = get_dependencies(digest).ok_or_else(|| {
            anyhow::anyhow!(
                "store artifact dependency '{digest}' is not present in the config context"
            )
        })?;
        for dependency in dependencies {
            visit(&dependency, artifacts, get_dependencies)?;
        }

        Ok(())
    }

    let mut artifacts = BTreeSet::new();
    for root in roots {
        visit(root, &mut artifacts, &mut get_dependencies)?;
    }

    Ok(artifacts)
}

async fn build_kernel(
    kernel: Option<&str>,
    flex: Option<&str>,
    context: &mut ConfigContext,
) -> Result<String> {
    if let Some(digest) = kernel {
        return Ok(digest.to_string());
    }

    let bc = Bc::new().build(context).await?;
    let elfutils = Elfutils::new().build(context).await?;
    let flex = flex.ok_or_else(|| anyhow::anyhow!("Flex is required to build the kernel"))?;
    LinuxKernel::new()
        .with_bc(&bc)
        .with_elfutils(&elfutils)
        .with_flex(flex)
        .build(context)
        .await
}

async fn build_grub(
    grub: Option<&str>,
    flex: Option<&str>,
    context: &mut ConfigContext,
) -> Result<String> {
    if let Some(digest) = grub {
        return Ok(digest.to_string());
    }

    let flex = flex.ok_or_else(|| anyhow::anyhow!("Flex is required to build GRUB"))?;
    Grub::new().with_flex(flex).build(context).await
}

fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("ISO image name must not be empty");
    }
    if name != name.to_lowercase() {
        bail!("ISO image name must be lowercase: '{name}'");
    }
    for character in name.chars() {
        if !matches!(character, 'a'..='z' | '0'..='9' | '-' | '.' | '_') {
            bail!(
                "ISO image name has invalid character '{character}': '{name}'. \
                 Allowed: lowercase letters, digits, and - . _"
            );
        }
    }
    Ok(())
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::validate_name;

    #[test]
    fn accepts_lowercase_iso_names() {
        assert!(validate_name("vorpal-iso.image_1").is_ok());
    }

    #[test]
    fn rejects_invalid_iso_names() {
        assert!(validate_name("Vorpal").is_err());
        assert!(validate_name("vorpal iso").is_err());
        assert!(validate_name("").is_err());
    }
}
