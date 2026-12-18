//! Logitech 板载配置使用的 CRC-CCITT（初值 0xFFFF，等价 CCITT-FALSE）。
//! 算法与 libratbag / g304-manager 中 Logitech 提供的实现一致。

pub fn crc_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        let temp: u16 = (crc >> 8) ^ (b as u16);
        crc <<= 8;
        let mut quick: u16 = temp ^ (temp >> 4);
        crc ^= quick;
        quick <<= 5;
        crc ^= quick;
        quick <<= 7;
        crc ^= quick;
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_ccitt_false_check_value() {
        // CRC-16/CCITT-FALSE 的标准校验值
        assert_eq!(crc_ccitt(b"123456789"), 0x29B1);
    }

    #[test]
    fn crc_is_order_sensitive() {
        assert_ne!(crc_ccitt(&[1, 2, 3]), crc_ccitt(&[3, 2, 1]));
    }
}
