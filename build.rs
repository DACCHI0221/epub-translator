fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/app_icon.ico");
        let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();

        if target_env == "gnu" && manifest_dir.contains(' ') {
            // GNU windres fails to quote -I paths containing spaces when calling cc1.
            let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
            let ico_src = std::path::Path::new(&manifest_dir)
                .join("assets")
                .join("app_icon.ico");
            let ico_dst = out_dir.join("app_icon.ico");
            std::fs::copy(&ico_src, &ico_dst).expect("copy app_icon.ico to OUT_DIR");

            let rc_path = out_dir.join("main_res.rc");
            let rc_content = format!(
                "#pragma code_page(65001)\n\
                 1 ICON \"app_icon.ico\"\n\
                 1 VERSIONINFO\n\
                 FILEVERSION 1,0,1,0\n\
                 PRODUCTVERSION 1,0,1,0\n\
                 {{\n\
                   BLOCK \"StringFileInfo\" {{\n\
                     BLOCK \"040904b0\" {{\n\
                       VALUE \"ProductName\", \"EPUB 번역기\"\n\
                       VALUE \"FileDescription\", \"EPUB 번역기\"\n\
                     }}\n\
                   }}\n\
                   BLOCK \"VarFileInfo\" {{\n\
                     VALUE \"Translation\", 0x0409, 0x04b0\n\
                   }}\n\
                 }}\n"
            );
            std::fs::write(&rc_path, rc_content).expect("write main_res.rc");

            let obj_path = out_dir.join("main_res.o");
            let status = std::process::Command::new("windres")
                .current_dir(&out_dir)
                .args(["--target", "pe-x86-64", "main_res.rc", "main_res.o"])
                .status()
                .expect("run windres");
            assert!(status.success(), "windres failed with {status}");
            println!("cargo:rustc-link-arg={}", obj_path.display());
        } else {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/app_icon.ico");
            res.set("ProductName", "EPUB 번역기");
            res.set("FileDescription", "EPUB 번역기");
            res.compile().expect("failed to compile Windows icon resource");
        }
    }
}
