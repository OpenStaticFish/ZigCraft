//! Validated SPIR-V shared by all render passes and local shader checks.
//!
//! Use `zc_shaders::shader!("terrain.vert")` to require a shader at compile
//! time. The entries in [SHADERS] are ordered by source file name.
include!(concat!(env!("OUT_DIR"), "/shaders.rs"));

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validated_modules_have_spirv_magic_and_whole_words() {
        for &(name, bytes) in SHADERS {
            assert_eq!(bytes.len() % 4, 0, "{name}");
            assert_eq!(
                bytes.get(..4),
                Some(0x07230203u32.to_le_bytes().as_slice()),
                "{name}"
            );
        }
        assert!(SHADERS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(!shader!("terrain.vert").is_empty());
    }
}
