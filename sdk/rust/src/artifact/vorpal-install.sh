#!/usr/bin/env bash
set -euo pipefail

INSTALL_USER=vorpal
INSTALL_HOSTNAME=vorpal
SWAP_SIZE=8G
PASSWORD_FILE=
ASSUME_YES=0

usage() {
    cat <<'EOF'
Usage: vorpal-install [--user NAME] [--hostname NAME] [--swap SIZE] [--password-file FILE] [--yes] DISK
EOF
}

fail() {
    printf 'vorpal-install: %s\n' "$*" >&2
    exit 1
}

while (($#)); do
    case "$1" in
        --user)
            (($# >= 2)) || fail "--user requires a value"
            INSTALL_USER=$2
            shift 2
            ;;
        --hostname)
            (($# >= 2)) || fail "--hostname requires a value"
            INSTALL_HOSTNAME=$2
            shift 2
            ;;
        --swap)
            (($# >= 2)) || fail "--swap requires a value"
            SWAP_SIZE=$2
            shift 2
            ;;
        --password-file)
            (($# >= 2)) || fail "--password-file requires a value"
            PASSWORD_FILE=$2
            shift 2
            ;;
        --yes)
            ASSUME_YES=1
            shift
            ;;
        --help|-h)
            usage
            exit 0
            ;;
        --)
            shift
            break
            ;;
        -*)
            fail "unknown option: $1"
            ;;
        *)
            break
            ;;
    esac
done

[[ $# -eq 1 ]] || {
    usage >&2
    exit 2
}
DISK=$1

[[ $EUID -eq 0 ]] || fail "must be run as root"
[[ -d /sys/firmware/efi ]] || fail "boot the live system in UEFI mode before installing"
[[ $INSTALL_USER =~ ^[a-z_][a-z0-9_-]*$ ]] || fail "invalid username: $INSTALL_USER"
[[ $INSTALL_HOSTNAME =~ ^[a-zA-Z0-9-]+$ ]] || fail "invalid hostname: $INSTALL_HOSTNAME"
[[ -b $DISK ]] || fail "not a block device: $DISK"
[[ $(lsblk -dno TYPE "$DISK") == disk ]] || fail "target must be a whole-disk device: $DISK"

if lsblk -nrpo MOUNTPOINT "$DISK" | awk 'NF { mounted = 1 } END { exit !mounted }'; then
    fail "target disk or one of its partitions is mounted: $DISK"
fi

LIVE_ISO=$(blkid -L VORPAL 2>/dev/null || true)
if [[ -n $LIVE_ISO ]]; then
    LIVE_PARENT_NAME=$(lsblk -no PKNAME "$LIVE_ISO" 2>/dev/null | head -n 1 | tr -d '[:space:]' || true)
    if [[ -n $LIVE_PARENT_NAME ]]; then
        LIVE_DEVICE=$(readlink -f "/dev/$LIVE_PARENT_NAME")
    else
        LIVE_DEVICE=$(readlink -f "$LIVE_ISO")
    fi
    [[ $(readlink -f "$DISK") != "$LIVE_DEVICE" ]] || fail "refusing to overwrite the live installation media"
else
    fail "could not locate the live ISO volume labeled VORPAL"
fi

if [[ $ASSUME_YES -eq 0 ]]; then
    lsblk "$DISK"
    printf 'This will erase all data on %s. Type the exact disk path to continue: ' "$DISK"
    IFS= read -r CONFIRMATION
    [[ $CONFIRMATION == "$DISK" ]] || fail "disk confirmation did not match"
fi

if [[ -n $PASSWORD_FILE ]]; then
    [[ -r $PASSWORD_FILE ]] || fail "password file is not readable: $PASSWORD_FILE"
    USER_PASSWORD=
    IFS= read -r USER_PASSWORD < "$PASSWORD_FILE" || true
    ROOT_PASSWORD=$USER_PASSWORD
else
    read -r -s -p "Password for $INSTALL_USER: " USER_PASSWORD
    printf '\n'
    read -r -s -p "Confirm password for $INSTALL_USER: " USER_PASSWORD_CONFIRMATION
    printf '\n'
    [[ $USER_PASSWORD == "$USER_PASSWORD_CONFIRMATION" ]] || fail "user passwords do not match"

    read -r -s -p "Password for root: " ROOT_PASSWORD
    printf '\n'
    read -r -s -p "Confirm password for root: " ROOT_PASSWORD_CONFIRMATION
    printf '\n'
    [[ $ROOT_PASSWORD == "$ROOT_PASSWORD_CONFIRMATION" ]] || fail "root passwords do not match"
    unset USER_PASSWORD_CONFIRMATION ROOT_PASSWORD_CONFIRMATION
fi
[[ -n $USER_PASSWORD ]] || fail "user password must not be empty"
[[ -n $ROOT_PASSWORD ]] || fail "root password must not be empty"

USER_PASSWORD_HASH=$(printf '%s\n' "$USER_PASSWORD" | openssl passwd -6 -stdin)
ROOT_PASSWORD_HASH=$(printf '%s\n' "$ROOT_PASSWORD" | openssl passwd -6 -stdin)
unset USER_PASSWORD ROOT_PASSWORD

SWAP_UPPER=${SWAP_SIZE^^}
if [[ ! $SWAP_UPPER =~ ^([0-9]+)([GM])?$ ]]; then
    fail "swap size must be an integer number of MiB or GiB: $SWAP_SIZE"
fi
SWAP_NUMBER=$((10#${BASH_REMATCH[1]}))
case "${BASH_REMATCH[2]}" in
    G) SWAP_MIB=$((SWAP_NUMBER * 1024)) ;;
    M|"") SWAP_MIB=$SWAP_NUMBER ;;
esac
((SWAP_MIB > 0)) || fail "swap size must be greater than zero"

DISK_MIB=$(( $(blockdev --getsize64 "$DISK") / 1024 / 1024 ))
ROOT_MIB=$((DISK_MIB - 1 - 512 - SWAP_MIB - 1))
((ROOT_MIB >= 1024)) || fail "disk is too small for a 512 MiB EFI partition, root, and swap"

wipefs -a "$DISK"
sfdisk --wipe always --label gpt "$DISK" <<EOF
size=512MiB, type=uefi, name=boot
size=${ROOT_MIB}MiB, type=linux, name=vorpal
type=swap, name=swap
EOF
partx -u "$DISK" || true
udevadm settle || true

mapfile -t PARTITIONS < <(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "part" { print $1 }')
[[ ${#PARTITIONS[@]} -eq 3 ]] || fail "expected three disk partitions, found ${#PARTITIONS[@]}"
EFI_PARTITION=${PARTITIONS[0]}
ROOT_PARTITION=${PARTITIONS[1]}
SWAP_PARTITION=${PARTITIONS[2]}

mkfs.vfat -F 32 -n boot "$EFI_PARTITION"
mkfs.ext4 -F -L vorpal "$ROOT_PARTITION"
mkswap -L swap "$SWAP_PARTITION"

TARGET=/mnt/vorpal-target
ISO_MOUNT=/mnt/vorpal-install-iso
SQUASH_MOUNT=/mnt/vorpal-install-rootfs
INSTALLER_FILES=/usr/lib/vorpal-install

for mount_path in "$TARGET" "$TARGET/boot" "$ISO_MOUNT" "$SQUASH_MOUNT"; do
    mountpoint -q "$mount_path" && fail "mount path is already in use: $mount_path"
done

cleanup() {
    local mount_path
    for mount_path in "$TARGET/boot" "$TARGET" "$SQUASH_MOUNT" "$ISO_MOUNT"; do
        if mountpoint -q "$mount_path"; then
            umount "$mount_path" || true
        fi
    done
}
trap cleanup EXIT
trap 'exit 130' INT TERM

mkdir -p "$TARGET" "$ISO_MOUNT" "$SQUASH_MOUNT"
mount "$ROOT_PARTITION" "$TARGET"
mkdir -p "$TARGET/boot" "$TARGET/proc" "$TARGET/sys" "$TARGET/dev" "$TARGET/run" "$TARGET/tmp"
mount "$EFI_PARTITION" "$TARGET/boot"

mount -t iso9660 -o ro "$LIVE_ISO" "$ISO_MOUNT"
mount -t squashfs -o loop,ro "$ISO_MOUNT/vorpal/rootfs.squashfs" "$SQUASH_MOUNT"
cp -a "$SQUASH_MOUNT/." "$TARGET/"

mkdir -p "$TARGET/etc" "$TARGET/home"
cat > "$TARGET/etc/fstab" <<'EOF'
LABEL=vorpal / ext4 defaults 0 1
LABEL=boot /boot vfat umask=0077 0 2
LABEL=swap none swap defaults 0 0
EOF
printf '%s\n' "$INSTALL_HOSTNAME" > "$TARGET/etc/hostname"
tr -d '-' < /proc/sys/kernel/random/uuid > "$TARGET/etc/machine-id"
mkdir -p "$TARGET/boot" "$TARGET/proc" "$TARGET/sys" "$TARGET/dev" "$TARGET/run" "$TARGET/tmp"

if [[ $INSTALL_USER != vorpal ]] && {
    grep -q "^${INSTALL_USER}:" "$TARGET/etc/passwd" ||
        grep -q "^${INSTALL_USER}:" "$TARGET/etc/group"
}; then
    fail "username already exists in the live system: $INSTALL_USER"
fi
grep -q '^vorpal:x:1000:1000:' "$TARGET/etc/passwd" || fail "live image is missing the vorpal user"

rm -rf "$TARGET/etc/systemd/system/getty@.service.d" \
    "$TARGET/etc/systemd/system/serial-getty@.service.d"
rm -f "$TARGET/etc/systemd/system/multi-user.target.wants/vorpal-autologin@tty1.service" \
    "$TARGET/etc/systemd/system/graphical.target.wants/vorpal-autologin@tty1.service" \
    "$TARGET/etc/systemd/system/vorpal-autologin@.service" \
    "$TARGET/etc/systemd/system/multi-user.target.wants/vorpal-booted.service" \
    "$TARGET/etc/systemd/system/vorpal-booted.service" \
    "$TARGET/etc/tmpfiles.d/vorpal-home.conf"
mkdir -p "$TARGET/etc/systemd/system/getty.target.wants" \
    "$TARGET/etc/systemd/system/multi-user.target.wants"
ln -sfn /usr/lib/systemd/system/getty@.service \
    "$TARGET/etc/systemd/system/getty.target.wants/getty@tty1.service"
if [[ ! -e $TARGET/usr/lib/systemd/system/multi-user.target.wants/getty.target &&
    ! -e $TARGET/etc/systemd/system/multi-user.target.wants/getty.target ]]; then
    ln -s /usr/lib/systemd/system/getty.target \
        "$TARGET/etc/systemd/system/multi-user.target.wants/getty.target"
fi

awk -F: -v username="$INSTALL_USER" '
    BEGIN { OFS = ":" }
    $1 == "vorpal" && $3 == "1000" {
        $1 = username
        $6 = "/home/" username
    }
    { print }
' "$TARGET/etc/passwd" > "$TARGET/etc/passwd.tmp"
mv "$TARGET/etc/passwd.tmp" "$TARGET/etc/passwd"

awk -F: -v username="$INSTALL_USER" '
    BEGIN { OFS = ":" }
    $1 == "vorpal" && $3 == "1000" { $1 = username }
    $1 == "video" || $1 == "audio" || $1 == "input" {
        count = split($4, members, ",")
        updated = ""
        for (member_index = 1; member_index <= count; member_index++) {
            member = members[member_index] == "vorpal" ? username : members[member_index]
            if (member != "") {
                updated = updated == "" ? member : updated "," member
            }
        }
        $4 = updated
    }
    { print }
' "$TARGET/etc/group" > "$TARGET/etc/group.tmp"
mv "$TARGET/etc/group.tmp" "$TARGET/etc/group"

LOGIN_DAYS=$(( $(date +%s) / 86400 ))
USER_HASH=$USER_PASSWORD_HASH ROOT_HASH=$ROOT_PASSWORD_HASH LOGIN_DAYS=$LOGIN_DAYS \
    INSTALL_USER=$INSTALL_USER awk -F: '
        BEGIN { OFS = ":" }
        $1 == "root" {
            $2 = ENVIRON["ROOT_HASH"]
            $3 = ENVIRON["LOGIN_DAYS"]
            $4 = 0
            $5 = 99999
            $6 = 7
            $7 = ""
            $8 = ""
            $9 = ""
        }
        $1 == "vorpal" {
            $1 = ENVIRON["INSTALL_USER"]
            $2 = ENVIRON["USER_HASH"]
            $3 = ENVIRON["LOGIN_DAYS"]
            $4 = 0
            $5 = 99999
            $6 = 7
            $7 = ""
            $8 = ""
            $9 = ""
        }
        { print }
    ' "$TARGET/etc/shadow" > "$TARGET/etc/shadow.tmp"
mv "$TARGET/etc/shadow.tmp" "$TARGET/etc/shadow"
chmod 0600 "$TARGET/etc/shadow"
unset USER_PASSWORD_HASH ROOT_PASSWORD_HASH

mkdir -p "$TARGET/home/$INSTALL_USER"
chown 1000:1000 "$TARGET/home/$INSTALL_USER"
chmod 0700 "$TARGET/home/$INSTALL_USER"
if [[ -f $TARGET/etc/systemd/system/vorpal.service ]]; then
    sed -i "s/^User=vorpal$/User=$INSTALL_USER/" "$TARGET/etc/systemd/system/vorpal.service"
fi

mkdir -p "$TARGET/boot/EFI/BOOT" "$TARGET/boot/EFI/vorpal" "$TARGET/boot/vorpal"
cp "$INSTALLER_FILES/{efi_binary}" "$TARGET/boot/EFI/BOOT/{efi_binary}"
cp "$INSTALLER_FILES/vmlinuz" "$TARGET/boot/vorpal/vmlinuz"
cp "$INSTALLER_FILES/initrd.img" "$TARGET/boot/vorpal/initrd.img"
cat > "$TARGET/boot/EFI/vorpal/grub.cfg" <<'EOF'
set timeout=3
set default=0
menuentry "Vorpal Linux" {
    linux /vorpal/vmlinuz root=LABEL=vorpal rootfstype=ext4 rw console=tty0 console={serial},115200
    initrd /vorpal/initrd.img
}
EOF

sync
umount "$TARGET/boot"
umount "$TARGET"
printf 'Vorpal installed to %s. Remove the installation media and reboot.\n' "$DISK"
