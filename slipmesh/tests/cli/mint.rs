use crate::common::{Config, MESH, edited, mint, minted};

#[cfg(unix)]
#[test]
fn fmt_and_mint_through_a_symlink_write_into_its_target_and_keep_the_link() {
    let config = Config::holding(MESH);
    let target = config.path.with_file_name("target.yaml");
    std::fs::rename(&config.path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &config.path).unwrap();
    let is_link = || {
        std::fs::symlink_metadata(&config.path)
            .unwrap()
            .file_type()
            .is_symlink()
    };
    let ran = config.run(&["fmt"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    assert!(is_link());
    assert_ne!(std::fs::read_to_string(&target).unwrap(), MESH);
    mint(&config);
    assert!(is_link());
    assert!(
        std::fs::read_to_string(&target)
            .unwrap()
            .contains("private_key")
    );
}

#[test]
fn mint_with_no_secret_to_create_still_writes_the_reference_value_the_file_leaves_out() {
    let config = minted();
    edited(&config, |network| {
        network["mesh"]
            .as_mapping_mut()
            .unwrap()
            .shift_remove("interface_prefix");
    });
    let ran = config.run(&["mint"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    assert!(!ran.stdout.contains("minted"), "{}", ran.stdout);
    assert!(
        ran.stdout.contains("mesh.interface_prefix"),
        "{}",
        ran.stdout
    );
    assert_eq!(config.documents()[0]["mesh"]["interface_prefix"], "mesh-");
}

#[test]
fn mint_writes_nothing_when_a_node_would_be_refused_with_what_it_minted() {
    // With any `jc` but 0, which is never drawn, `validate` refuses these two.
    let config = Config::holding(MESH);
    edited(&config, |network| {
        network["mesh"]["links"]["a-b"]["amneziawg"]["obfuscation"] =
            sliplib_yaml::from_str("{jmin: 80, jmax: 70}").unwrap();
    });
    let before = config.text();
    let ran = config.run(&["mint"]);
    assert_eq!(ran.code, Some(1));
    assert_eq!(ran.stdout, "");
    assert!(
        ran.stderr.contains("interface \"mesh-node-b\""),
        "{}",
        ran.stderr
    );
    assert_eq!(config.text(), before);
}

#[test]
fn mint_with_nothing_to_write_leaves_the_files_and_their_comments_as_they_are() {
    let config = minted();
    let commented = format!("# kept by hand\n{}", config.text());
    std::fs::write(&config.path, &commented).unwrap();
    let ran = config.run(&["mint"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    assert_eq!(ran.stdout, "");
    assert_eq!(config.text(), commented);
}
