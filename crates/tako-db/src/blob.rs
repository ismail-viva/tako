//! zstd helpers for blob columns (`transcript_entry.body_zstd`, `terminal_snapshot.grid_zstd`).

use crate::DbError;

/// zstd level: fast, still small for terminal text.
const LEVEL: i32 = 3;

/// Compresses `data` for a blob column.
///
/// # Errors
///
/// [`DbError::Blob`] when zstd fails.
pub fn compress(data: &[u8]) -> Result<Vec<u8>, DbError> {
    zstd::encode_all(data, LEVEL).map_err(|source| DbError::Blob {
        action: "compress",
        source,
    })
}

/// Decompresses a blob column.
///
/// # Errors
///
/// [`DbError::Blob`] when the bytes aren't zstd.
pub fn decompress(blob: &[u8]) -> Result<Vec<u8>, DbError> {
    zstd::decode_all(blob).map_err(|source| DbError::Blob {
        action: "decompress",
        source,
    })
}

/// Compresses text.
///
/// # Errors
///
/// As [`compress`].
pub fn compress_str(text: &str) -> Result<Vec<u8>, DbError> {
    compress(text.as_bytes())
}

/// Decompresses a blob that holds UTF-8 text.
///
/// # Errors
///
/// As [`decompress`], or [`DbError::NotUtf8`].
pub fn decompress_str(blob: &[u8]) -> Result<String, DbError> {
    String::from_utf8(decompress(blob)?).map_err(|_| DbError::NotUtf8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_bytes_and_text() {
        let data: Vec<u8> = (0..10_000u32)
            .flat_map(|i| (i % 251).to_le_bytes())
            .collect();
        assert_eq!(decompress(&compress(&data).unwrap()).unwrap(), data);
        assert_eq!(
            decompress(&compress(&[]).unwrap()).unwrap(),
            Vec::<u8>::new()
        );
        let text = "héllo \u{1b}[31mred\u{1b}[0m\n".repeat(500);
        let packed = compress_str(&text).unwrap();
        assert!(packed.len() < text.len() / 10);
        assert_eq!(decompress_str(&packed).unwrap(), text);
    }

    #[test]
    fn refuses_bytes_that_are_not_zstd() {
        assert!(matches!(
            decompress(b"not zstd"),
            Err(DbError::Blob {
                action: "decompress",
                ..
            })
        ));
        let latin1 = compress(&[0xff, 0xfe]).unwrap();
        assert!(matches!(decompress_str(&latin1), Err(DbError::NotUtf8)));
    }
}
