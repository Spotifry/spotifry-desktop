fn main() {
    #[cfg(windows)]
    {
        let version = std::env::var("CARGO_PKG_VERSION").unwrap();
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/app-icons/spotifry.ico")
            .set("ProductName", "Spotifry")
            .set("FileDescription", "Spotifry")
            .set("CompanyName", "Spotifry")
            .set("ProductVersion", &version)
            .set("FileVersion", &version);
        res.compile().unwrap();
    }
}
