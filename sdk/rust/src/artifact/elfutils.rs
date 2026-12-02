use crate::{
    api::artifact::ArtifactSystem::{Aarch64Linux, X8664Linux},
    artifact::{step, Artifact, ArtifactSource},
    context::ConfigContext,
};
use anyhow::Result;
use indoc::formatdoc;

/// Artifact for elfutils' `libelf` library, built from source.
#[derive(Default)]
pub struct Elfutils;

impl Elfutils {
    /// Creates a builder for elfutils.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Builds the elfutils `libelf` artifact for the context's target system.
    ///
    /// # Errors
    ///
    /// Returns an error if registering the source or artifact fails.
    pub async fn build(self, context: &mut ConfigContext) -> Result<String> {
        let name = "elfutils";
        let version = "0.193";
        let path =
            format!("https://sourceware.org/elfutils/ftp/{version}/{name}-{version}.tar.bz2");
        let source = ArtifactSource::new(name, &path).build();
        let script = formatdoc! {"
            mkdir -p \"$VORPAL_OUTPUT/lib/pkgconfig\"
            mkdir -p \"$PWD/pkg-config-shim\"
            cat > \"$PWD/pkg-config-shim/pkg-config\" <<'EOF'
            #!/bin/sh
            case \"$1\" in
                --version) echo 0.29.2 ;;
                --atleast-pkgconfig-version) exit 0 ;;
                *) exit 1 ;;
            esac
            EOF
            chmod +x \"$PWD/pkg-config-shim/pkg-config\"
            export PATH=\"$PWD/pkg-config-shim:$PATH\"
            pushd ./source/{name}/{name}-{version}
            ./configure \
                --without-bzlib \
                --without-zstd \
                --prefix=\"$VORPAL_OUTPUT\" \
                --disable-debuginfod \
                --enable-libdebuginfod=dummy
            make
            make -C libelf install
            cp config/libelf.pc \"$VORPAL_OUTPUT/lib/pkgconfig/libelf.pc\"",
        };
        let steps = vec![step::shell(context, &[], &[], script, &[]).await?];

        Artifact::new(name, steps, vec![Aarch64Linux, X8664Linux])
            .with_aliases(vec![format!("{name}:{version}")])
            .with_sources(vec![source])
            .build(context)
            .await
    }
}
