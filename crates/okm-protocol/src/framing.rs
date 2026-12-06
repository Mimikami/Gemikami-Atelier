use thiserror::Error;

pub const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FramingError {
    #[error("frame payload is empty")]
    EmptyFrame,
    #[error("frame payload exceeds max size ({0} > {MAX_FRAME_SIZE})")]
    FrameTooLarge(usize),
}

pub fn encode_frame(payload: &[u8]) -> Result<Vec<u8>, FramingError> {
    if payload.is_empty() {
        return Err(FramingError::EmptyFrame);
    }
    if payload.len() > MAX_FRAME_SIZE {
        return Err(FramingError::FrameTooLarge(payload.len()));
    }
    let len = payload.len() as u32;
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

pub fn decode_frame_len(header: [u8; 4]) -> Result<usize, FramingError> {
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 {
        return Err(FramingError::EmptyFrame);
    }
    if len > MAX_FRAME_SIZE {
        return Err(FramingError::FrameTooLarge(len));
    }
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_decode_boundaries() {
        assert_eq!(encode_frame(&[]), Err(FramingError::EmptyFrame));
        assert_eq!(decode_frame_len([0, 0, 0, 0]), Err(FramingError::EmptyFrame));

        let too_big = ((MAX_FRAME_SIZE + 1) as u32).to_le_bytes();
        assert_eq!(
            decode_frame_len(too_big),
            Err(FramingError::FrameTooLarge(MAX_FRAME_SIZE + 1))
        );

        let payload = br#"{"jsonrpc":"2.0","method":"session.ping"}"#;
        let frame = encode_frame(payload).unwrap();
        let hdr: [u8; 4] = frame[..4].try_into().unwrap();
        let len = decode_frame_len(hdr).unwrap();
        assert_eq!(len, payload.len());
        assert_eq!(&frame[4..], payload);
    }
}
