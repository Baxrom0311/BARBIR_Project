use qrcode::{Color, EcLevel, QrCode};
use std::net::{IpAddr, UdpSocket};

fn is_real_lan_ipv4(v4: std::net::Ipv4Addr) -> bool {
    if v4.is_loopback() || v4.is_unspecified() || v4.is_link_local() {
        return false;
    }
    let o = v4.octets();
    // Skip VirtualBox Host-Only (192.168.56.x), libvirt/KVM (192.168.122.x), WSL/Hyper-V (192.168.137.x)
    // and the default Docker bridge (172.17.x.x). Other 172.16/12 ranges (e.g. the iPhone hotspot
    // 172.20.10.x or corporate LANs) are legitimate Wi-Fi networks and MUST be kept.
    !((o[0] == 192 && o[1] == 168 && (o[2] == 56 || o[2] == 122 || o[2] == 137))
        || (o[0] == 172 && o[1] == 17))
}

/// Detects this Windows PC's active real Wi-Fi/LAN IPv4 address (e.g. `192.168.0.176`),
/// skipping VirtualBox/VMware/WSL virtual adapters, without requiring internet access.
pub fn detect_lan_ip() -> String {
    for target in [
        "8.8.8.8:80",
        "1.1.1.1:80",
        "192.168.0.1:80",
        "192.168.1.1:80",
        "192.168.100.1:80",
        "10.0.0.1:80",
        "172.20.10.1:80",
    ] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    if let IpAddr::V4(v4) = addr.ip() {
                        if is_real_lan_ipv4(v4) {
                            return v4.to_string();
                        }
                    }
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for b in input.bytes() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Builds a `baribiz://pair?url=...&token=...&store=...` URI 100% compatible with
/// Mobile's `parsePairingCode()`.
pub fn build_pairing_uri(base_url: &str, sync_token: &str, store_name: &str) -> String {
    let clean_url = base_url.trim().trim_end_matches('/');
    let clean_tok = sync_token.trim();
    let clean_store = if store_name.trim().is_empty() {
        "Bari Biz!"
    } else {
        store_name.trim()
    };
    let mut uri = format!("baribiz://pair?url={}", percent_encode(clean_url));
    if !clean_tok.is_empty() {
        uri.push_str(&format!("&token={}", percent_encode(clean_tok)));
    }
    uri.push_str(&format!("&store={}", percent_encode(clean_store)));
    uri
}

/// Renders an ISO-18004 QR code into a razor-sharp `slint::Image` (pure `#09090B` modules on `#FFFFFF`).
pub fn render_qr_slint_image(data: &str, target_px: u32) -> Option<slint::Image> {
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M).ok()?;
    let modules = code.width() as u32;
    let quiet: u32 = 4;
    let total_modules = modules + quiet * 2;
    let scale = (target_px / total_modules).max(4);
    let img_size = total_modules * scale;

    let mut rgba = vec![255u8; (img_size * img_size * 4) as usize];
    for my in 0..modules {
        for mx in 0..modules {
            if code[(mx as usize, my as usize)] == Color::Dark {
                let start_x = (mx + quiet) * scale;
                let start_y = (my + quiet) * scale;
                for dy in 0..scale {
                    let row = (start_y + dy) * img_size;
                    for dx in 0..scale {
                        let idx = ((row + start_x + dx) * 4) as usize;
                        rgba[idx] = 9;
                        rgba[idx + 1] = 9;
                        rgba[idx + 2] = 11;
                        rgba[idx + 3] = 255;
                    }
                }
            }
        }
    }

    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &rgba,
        img_size,
        img_size,
    );
    Some(slint::Image::from_rgba8(buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pairing_uri_and_qr_render() {
        let uri = build_pairing_uri("http://192.168.1.50:8080/", "tok-123", "Bari Biz!");
        assert!(uri.starts_with("baribiz://pair?url=http%3A%2F%2F192.168.1.50%3A8080"));
        assert!(uri.contains("&token=tok-123"));
        assert!(uri.contains("&store=Bari%20Biz%21"));

        let img = render_qr_slint_image(&uri, 260).expect("qr image rendered");
        assert!(img.size().width >= 140);
        assert_eq!(img.size().width, img.size().height);
    }
}
