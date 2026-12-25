//! Which driver draws.

use super::*;

/// A fake file system root with the given files.
fn root_with(files: &[&str]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for file in files {
        let path = root.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "{}").unwrap();
    }
    root
}

fn software(root: &Path, file: &str) -> Option<PathBuf> {
    Some(root.join(file))
}

/// Finding P7 of the audit of 25 December 2026: with the drivers of two
/// architectures installed (the 32-bit Mesa beside the 64-bit one, as on
/// every machine with Steam), the first file by name won:
/// `lvp_icd.i686.json`, whose library a 64-bit program cannot load.
///
/// Fails without `driver_for` in `src/startup.rs` (the first file by name
/// is then taken again).
#[test]
fn the_software_driver_is_the_one_of_the_architecture_of_the_program() {
    let both = root_with(&[
        "usr/share/vulkan/icd.d/lvp_icd.i686.json",
        "usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
    ]);
    let found =
        |architecture: &str| Graphics::detect_for(both.path(), architecture).software_driver;
    assert_eq!(
        found("x86_64"),
        software(both.path(), "usr/share/vulkan/icd.d/lvp_icd.x86_64.json")
    );
    assert_eq!(
        found("x86"),
        software(both.path(), "usr/share/vulkan/icd.d/lvp_icd.i686.json")
    );
    // Neither is a driver for a program of a third architecture.
    assert_eq!(found("aarch64"), None);

    // The running program asks for its own.
    let own = format!(
        "usr/share/vulkan/icd.d/lvp_icd.{}.json",
        match std::env::consts::ARCH {
            "x86" => "i686",
            "arm" => "armv7l",
            other => other,
        }
    );
    let mine = root_with(&["usr/share/vulkan/icd.d/lvp_icd.i686.json", own.as_str()]);
    assert_eq!(
        Graphics::detect(mine.path()).software_driver,
        software(mine.path(), &own)
    );

    // A file that names no architecture is taken where none names this
    // one, a file of another architecture never.
    let plain = root_with(&[
        "usr/share/vulkan/icd.d/lvp_icd.i686.json",
        "usr/share/vulkan/icd.d/lvp_icd.json",
    ]);
    assert_eq!(
        Graphics::detect_for(plain.path(), "x86_64").software_driver,
        software(plain.path(), "usr/share/vulkan/icd.d/lvp_icd.json")
    );
    // A directory with only the wrong one does not hide the right one in
    // a later directory.
    let later = root_with(&[
        "etc/vulkan/icd.d/lvp_icd.i686.json",
        "usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
    ]);
    assert_eq!(
        Graphics::detect_for(later.path(), "x86_64").software_driver,
        software(later.path(), "usr/share/vulkan/icd.d/lvp_icd.x86_64.json")
    );
}

#[test]
fn the_software_driver_is_found_where_vulkan_keeps_its_drivers() {
    let root = root_with(&[
        "usr/share/vulkan/icd.d/broadcom_icd.aarch64.json",
        "usr/share/vulkan/icd.d/lvp_icd.aarch64.json",
    ]);
    assert_eq!(
        Graphics::detect_for(root.path(), "aarch64").software_driver,
        software(root.path(), "usr/share/vulkan/icd.d/lvp_icd.aarch64.json")
    );

    // Asked for a program of that architecture (changed with finding P7 of
    // the audit of 25 December 2026: the file of another architecture is
    // no driver for this program; before, this passed on any machine).
    let root = root_with(&["etc/vulkan/icd.d/lvp_icd.x86_64.json"]);
    assert_eq!(
        Graphics::detect_for(root.path(), "x86_64").software_driver,
        software(root.path(), "etc/vulkan/icd.d/lvp_icd.x86_64.json")
    );

    let root = root_with(&["usr/share/vulkan/icd.d/radeon_icd.x86_64.json"]);
    assert_eq!(Graphics::detect(root.path()).software_driver, None);
    assert_eq!(
        Graphics::detect(Path::new("/nonexistent")).software_driver,
        None
    );
}

#[test]
fn the_gpu_of_the_raspberry_pi_is_known_to_draw_wrongly() {
    let pi = root_with(&["sys/module/v3d/version"]);
    assert!(Graphics::detect(pi.path()).gpu_draws_wrongly);

    let laptop = root_with(&["sys/module/i915/version"]);
    assert!(!Graphics::detect(laptop.path()).gpu_draws_wrongly);
}

fn graphics(software_driver: Option<&str>, gpu_draws_wrongly: bool) -> Graphics {
    Graphics {
        software_driver: software_driver.map(PathBuf::from),
        gpu_draws_wrongly,
    }
}

#[test]
fn auto_takes_the_gpu_unless_it_is_known_to_draw_wrongly() {
    let lvp = "/usr/share/vulkan/icd.d/lvp_icd.aarch64.json";
    assert_eq!(
        choose_render_path(Rendering::Auto, &graphics(Some(lvp), false)),
        Ok(RenderPath::Gpu)
    );
    assert_eq!(
        choose_render_path(Rendering::Auto, &graphics(Some(lvp), true)),
        Ok(RenderPath::Software {
            driver: PathBuf::from(lvp)
        })
    );
}

#[test]
fn auto_on_a_faulty_gpu_without_the_software_driver_says_so() {
    assert_eq!(
        choose_render_path(Rendering::Auto, &graphics(None, true)),
        Ok(RenderPath::FaultyGpu)
    );
}

#[test]
fn an_explicit_choice_is_kept() {
    let lvp = "/usr/share/vulkan/icd.d/lvp_icd.aarch64.json";
    assert_eq!(
        choose_render_path(Rendering::Gpu, &graphics(Some(lvp), true)),
        Ok(RenderPath::Gpu)
    );
    assert_eq!(
        choose_render_path(Rendering::Software, &graphics(Some(lvp), false)),
        Ok(RenderPath::Software {
            driver: PathBuf::from(lvp)
        })
    );
    assert!(
        choose_render_path(Rendering::Software, &graphics(None, false)).is_err(),
        "software rendering was asked for and is not there"
    );
}
