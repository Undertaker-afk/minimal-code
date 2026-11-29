use std::fs;

use base64::Engine;
use mc_attach::{
    AttachmentError, AttachmentLimits, Capability, FileRefError, MediaCaps, UserInput, validate, validate_turn,
};

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes
}

fn caps(vision: bool) -> MediaCaps {
    MediaCaps::new("mock-vision", vision)
}

#[test]
fn text_only_turn_needs_no_capability_and_counts_no_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let turn = validate(
        dir.path(),
        &[UserInput::Text("first".into()), UserInput::Text("second".into())],
        &caps(false),
    )
    .unwrap();
    assert_eq!(turn.text, "first\n\nsecond");
    assert!(turn.images.is_empty());
    assert_eq!(turn.total_bytes, 0);
}

#[test]
fn workspace_file_is_resolved_and_attached_as_labelled_text() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("note.txt"), "hello").unwrap();
    let turn = validate(
        dir.path(),
        &[
            UserInput::Text("read this".into()),
            UserInput::File {
                path: "note.txt".into(),
            },
        ],
        &caps(false),
    )
    .unwrap();
    assert_eq!(turn.text, "read this\n\n[attached file: note.txt]\nhello");
    assert_eq!(turn.total_bytes, 5);
}

#[test]
fn file_paths_obey_the_workspace_policy() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.txt"), "no").unwrap();
    let relative = format!("../{}", outside.path().file_name().unwrap().to_string_lossy());
    let error = validate(
        dir.path(),
        &[UserInput::File {
            path: format!("{relative}/secret.txt"),
        }],
        &caps(false),
    )
    .unwrap_err();
    assert!(
        matches!(error, AttachmentError::File(FileRefError::Escape { .. })),
        "unexpected error: {error:?}"
    );

    let missing = validate(
        dir.path(),
        &[UserInput::File {
            path: "missing.txt".into(),
        }],
        &caps(false),
    )
    .unwrap_err();
    assert!(matches!(missing, AttachmentError::File(_)));
}

#[test]
fn per_file_limit_names_actual_and_limit() {
    let dir = tempfile::tempdir().unwrap();
    let limits = AttachmentLimits {
        max_file_bytes: 3,
        ..AttachmentLimits::default()
    };
    fs::write(dir.path().join("note.txt"), "1234").unwrap();
    let error = validate_turn(
        dir.path(),
        &[UserInput::File {
            path: "note.txt".into(),
        }],
        &limits,
        &caps(false),
    )
    .unwrap_err();
    assert_eq!(
        error,
        AttachmentError::FileTooLarge {
            path: "note.txt".into(),
            actual: 4,
            limit: 3
        }
    );
}

#[test]
fn total_limit_names_actual_and_limit() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "123").unwrap();
    fs::write(dir.path().join("b.txt"), "456").unwrap();
    let limits = AttachmentLimits {
        max_total_bytes: 5,
        ..AttachmentLimits::default()
    };
    let error = validate_turn(
        dir.path(),
        &[
            UserInput::File { path: "a.txt".into() },
            UserInput::File { path: "b.txt".into() },
        ],
        &limits,
        &caps(false),
    )
    .unwrap_err();
    assert_eq!(error, AttachmentError::TotalTooLarge { actual: 6, limit: 5 });
}

#[test]
fn image_count_limit_names_actual_and_limit() {
    let dir = tempfile::tempdir().unwrap();
    let limits = AttachmentLimits {
        max_images: 1,
        ..AttachmentLimits::default()
    };
    let bytes = png(10, 10);
    let error = validate_turn(
        dir.path(),
        &[
            UserInput::ImageBytes {
                name: "a".into(),
                bytes: bytes.clone(),
            },
            UserInput::ImageBytes {
                name: "b".into(),
                bytes,
            },
        ],
        &limits,
        &caps(true),
    )
    .unwrap_err();
    assert_eq!(error, AttachmentError::TooManyImages { actual: 2, limit: 1 });
}

#[test]
fn pixel_limit_names_actual_and_limit() {
    let dir = tempfile::tempdir().unwrap();
    let limits = AttachmentLimits {
        max_image_width: 8,
        max_image_height: 100,
        ..AttachmentLimits::default()
    };
    let error = validate_turn(
        dir.path(),
        &[UserInput::ImageBytes {
            name: "wide".into(),
            bytes: png(9, 7),
        }],
        &limits,
        &caps(true),
    )
    .unwrap_err();
    assert_eq!(
        error,
        AttachmentError::ImageTooLarge {
            label: "wide".into(),
            actual_width: 9,
            actual_height: 7,
            limit_width: 8,
            limit_height: 100,
        }
    );
}

#[test]
fn missing_vision_capability_is_refused_before_reading_files() {
    let dir = tempfile::tempdir().unwrap();
    let error = validate(
        dir.path(),
        &[UserInput::Image {
            path: "does-not-exist.png".into(),
        }],
        &caps(false),
    )
    .unwrap_err();
    assert_eq!(
        error,
        AttachmentError::Unsupported {
            capability: Capability::Vision,
            model: "mock-vision".into(),
        }
    );
}

#[test]
fn inline_image_is_sniffed_and_base64_encoded() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = png(2, 3);
    let turn = validate(
        dir.path(),
        &[UserInput::ImageBytes {
            name: "file-with-a-lying-name.png".into(),
            bytes: bytes.clone(),
        }],
        &caps(true),
    )
    .unwrap();
    assert_eq!(turn.images.len(), 1);
    let image = &turn.images[0];
    assert_eq!(image.media_type, "image/png");
    assert_eq!((image.width, image.height), (2, 3));
    assert_eq!(image.data, base64::engine::general_purpose::STANDARD.encode(bytes));
    assert_eq!(turn.total_bytes, image.data.len() as u64 * 3 / 4);
}

#[test]
fn workspace_image_path_is_resolved_and_sniffed() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pixel.png"), png(7, 9)).unwrap();
    let turn = validate(
        dir.path(),
        &[UserInput::Image {
            path: "pixel.png".into(),
        }],
        &caps(true),
    )
    .unwrap();
    assert_eq!(turn.images.len(), 1);
    assert_eq!(turn.images[0].media_type, "image/png");
    assert_eq!((turn.images[0].width, turn.images[0].height), (7, 9));
    assert_eq!(turn.total_bytes, 24);
}

#[test]
fn unsupported_bytes_are_refused_even_with_an_image_extension() {
    let dir = tempfile::tempdir().unwrap();
    let error = validate(
        dir.path(),
        &[UserInput::ImageBytes {
            name: "actually-text.png".into(),
            bytes: b"plain text".to_vec(),
        }],
        &caps(true),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        AttachmentError::UnsupportedImageFormat { ref label } if label == "actually-text.png"
    ));
}
