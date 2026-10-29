#[derive(Default)]
pub struct Utf8Decoder {
    pending: Vec<u8>,
}

impl Utf8Decoder {
    pub fn push(&mut self, bytes: &[u8], eof: bool) -> String {
        self.pending.extend_from_slice(bytes);
        let mut result = String::new();
        let mut consumed = 0;
        while consumed < self.pending.len() {
            match std::str::from_utf8(&self.pending[consumed..]) {
                Ok(text) => {
                    result.push_str(text);
                    consumed = self.pending.len();
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    result.push_str(
                        std::str::from_utf8(&self.pending[consumed..consumed + valid]).unwrap(),
                    );
                    consumed += valid;
                    match error.error_len() {
                        Some(length) => {
                            result.push('\u{fffd}');
                            consumed += length;
                        }
                        None if eof => {
                            result.push('\u{fffd}');
                            consumed = self.pending.len();
                        }
                        None => break,
                    }
                }
            }
        }
        self.pending.drain(..consumed);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_byte_boundary_preserves_unicode() {
        let text = "中文🙂\u{1b}[31m hello";
        for boundary in 0..=text.len() {
            let mut decoder = Utf8Decoder::default();
            let a = decoder.push(&text.as_bytes()[..boundary], false);
            let b = decoder.push(&text.as_bytes()[boundary..], true);
            assert_eq!(a + &b, text);
        }
    }
}
