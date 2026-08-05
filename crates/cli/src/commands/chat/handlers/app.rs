pub(super) fn handle_app() {
    let local_ip = detect_local_ip();
    let default_port = 18787u16;

    let url = format!("http://{local_ip}:{default_port}");
    eprintln!("\x1b[1;36m♻ DTCloud Code Agent 移动端访问\x1b[0m");
    eprintln!("  \x1b[90m在手机浏览器中打开以下地址，即可实时查看当前 session:\x1b[0m");
    eprintln!("\n  \x1b[1;32m{url}\x1b[0m\n");

    match render_qr_terminal(&url) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("  \x1b[33mQR 码生成失败: {e}\x1b[0m");
            eprintln!("  \x1b[90m请手动在手机浏览器中打开上面的地址。\x1b[0m");
        }
    }

    eprintln!("\n  \x1b[90m提示: 确保手机和电脑在同一局域网内。\x1b[0m");
    eprintln!("  \x1b[90m如果 serve 未启动，请先运行 dtcode webui 启动本地 webui。\x1b[0m");
}

/// Detect the local network IP address (not loopback).
pub(super) fn detect_local_ip() -> String {
    // Try UDP connect to a public address to find our local IP.
    // We don't actually send data — just resolve the route.
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && ip.is_ipv4() {
                    return ip.to_string();
                }
            }
        }
    }
    "localhost".to_string()
}

/// Render a QR code in the terminal using Unicode block characters.
pub(super) fn render_qr_terminal(data: &str) -> Result<(), String> {
    use qrcode::render::unicode;
    use qrcode::QrCode;

    let code = QrCode::new(data).map_err(|e| format!("{e}"))?;
    let image = code
        .render::<unicode::Dense1x2>()
        .dark_color(unicode::Dense1x2::Dark)
        .light_color(unicode::Dense1x2::Light)
        .quiet_zone(false)
        .module_dimensions(1, 1)
        .build();

    for line in image.lines() {
        eprintln!("    {line}");
    }
    Ok(())
}
