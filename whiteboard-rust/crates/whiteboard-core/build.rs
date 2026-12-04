fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = root.ancestors().nth(3).unwrap();
    let android = repo.join("whiteboard/app/src/main/proto/whiteboard.proto");
    let apple = repo
        .join("whiteboard-apple/Packages/WhiteboardCore/Sources/WhiteboardCore/whiteboard.proto");
    println!("cargo:rerun-if-changed={}", android.display());
    println!("cargo:rerun-if-changed={}", apple.display());
    assert_eq!(
        std::fs::read(&android).unwrap(),
        std::fs::read(apple).unwrap(),
        "Apple/Android schemas differ"
    );
    let mut config = prost_build::Config::new();
    config.protoc_executable(protoc_bin_vendored::protoc_bin_path().unwrap());
    config
        .compile_protos(&[&android], &[android.parent().unwrap()])
        .unwrap();
}
