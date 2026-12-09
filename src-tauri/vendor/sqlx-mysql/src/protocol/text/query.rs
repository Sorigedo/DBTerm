use crate::io::ProtocolEncode;
use crate::protocol::Capabilities;

// https://dev.mysql.com/doc/internals/en/com-query.html

#[derive(Debug)]
pub(crate) struct Query<'q>(pub(crate) &'q str);

/// COM_QUERY already encoded in the session's character_set_client.
#[derive(Debug)]
pub(crate) struct EncodedQuery<'q>(pub(crate) &'q [u8]);

impl ProtocolEncode<'_, Capabilities> for EncodedQuery<'_> {
    fn encode_with(&self, buf: &mut Vec<u8>, _: Capabilities) -> Result<(), crate::Error> {
        buf.push(0x03);
        buf.extend_from_slice(self.0);
        Ok(())
    }
}

impl ProtocolEncode<'_, Capabilities> for Query<'_> {
    fn encode_with(&self, buf: &mut Vec<u8>, _: Capabilities) -> Result<(), crate::Error> {
        buf.push(0x03); // COM_QUERY
        buf.extend(self.0.as_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod dbterm_tests {
    use super::*;

    #[test]
    fn encoded_query_preserves_non_utf8_bytes_and_body_semicolons() {
        let sql = b"CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW BEGIN SET @a='\xe9'; SET @b='\xd6\xd0\xce\xc4'; END;";
        let mut packet = Vec::new();
        EncodedQuery(sql).encode_with(&mut packet, Capabilities::empty()).unwrap();
        assert_eq!(packet[0], 0x03);
        assert_eq!(&packet[1..], sql);
    }
}
