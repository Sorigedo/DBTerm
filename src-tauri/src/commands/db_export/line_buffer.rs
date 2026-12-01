//! Incremental newline framing for streamed HTTP exports.
#[derive(Default)]
pub(super) struct ExportLineBuffer {
    bytes: Vec<u8>,
    consumed: usize,
    scanned: usize,
}

impl ExportLineBuffer {
    pub(super) fn push(&mut self, chunk: &[u8]) {
        // Compact at most once per HTTP chunk, never once per row.
        if self.consumed != 0 {
            self.bytes.drain(..self.consumed);
            self.scanned -= self.consumed;
            self.consumed = 0;
        }
        self.bytes.extend_from_slice(chunk);
    }

    pub(super) fn next_line(&mut self) -> Option<&[u8]> {
        let Some(offset) = self.bytes[self.scanned..].iter().position(|byte| *byte == b'\n') else {
            self.scanned = self.bytes.len();
            return None;
        };
        let start = self.consumed;
        let end = self.scanned + offset + 1;
        self.consumed = end;
        self.scanned = end;
        Some(&self.bytes[start..end])
    }

    pub(super) fn remainder(&self) -> &[u8] { &self.bytes[self.consumed..] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consuming_lines_keeps_the_chunk_in_place() {
        let mut buffer = ExportLineBuffer::default();
        buffer.push(b"first\nsecond\npartial");
        let chunk_len = buffer.bytes.len();
        assert_eq!(buffer.next_line().unwrap(), b"first\n");
        assert_eq!(buffer.bytes.len(), chunk_len, "consuming one row must not shift the remaining chunk");
        assert_eq!(buffer.next_line().unwrap(), b"second\n");
        assert!(buffer.next_line().is_none());
        assert_eq!(buffer.remainder(), b"partial");
    }

    #[test]
    fn all_chunk_boundaries_preserve_newlines_utf8_empty_rows_and_tail() {
        let input = "[\"列\"]\r\n[\"String\"]\n\n[\"你好🌏\"]\n[null]".as_bytes();
        let expected: Vec<Vec<u8>> = input.split_inclusive(|byte| *byte == b'\n').map(<[u8]>::to_vec).collect();
        for size in 1..=input.len() {
            let mut buffer = ExportLineBuffer::default();
            let mut actual = Vec::new();
            for chunk in input.chunks(size) {
                buffer.push(chunk);
                while let Some(line) = buffer.next_line() { actual.push(line.to_vec()); }
            }
            if !buffer.remainder().is_empty() { actual.push(buffer.remainder().to_vec()); }
            assert_eq!(actual, expected, "chunk size {size}");
        }
    }

    #[test]
    fn a_long_row_across_chunks_and_a_fully_consumed_chunk_keep_all_bytes() {
        let mut buffer = ExportLineBuffer::default();
        for _ in 0..256 { buffer.push(&[b'x'; 4096]); assert!(buffer.next_line().is_none()); }
        buffer.push(b"\nnext\n");
        let row = buffer.next_line().unwrap();
        assert_eq!(row.len(), 256 * 4096 + 1);
        assert!(row[..row.len() - 1].iter().all(|byte| *byte == b'x'));
        assert_eq!(buffer.next_line().unwrap(), b"next\n");
        assert!(buffer.next_line().is_none());
        assert!(buffer.remainder().is_empty());
        buffer.push(b"last");
        assert!(buffer.next_line().is_none());
        assert_eq!(buffer.remainder(), b"last");
    }
}
