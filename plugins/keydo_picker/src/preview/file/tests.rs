use keydo_core::buffer::core::BufferLifetime;

use super::*;

#[test]
fn a_preview_buffer_is_built_while_held() {
    let path = std::env::temp_dir().join(format!("keydo-preview-{}.rs", std::process::id()));
    std::fs::write(&path, "fn main() {}\n").expect("write");
    let target = FileTarget::new(path.clone(), None);

    let result = load_preview(target, 0, &AtomicU64::new(0), &LanguageRegistry::default());
    std::fs::remove_file(&path).ok();

    let buffer = result.and_then(|result| result.buffer).expect("a preview");
    assert_eq!(buffer.lifetime(), BufferLifetime::WhileHeld);
}
