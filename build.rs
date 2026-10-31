fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("images/dubSeeStar.ico");
        res.compile()
            .expect("intégration de l'icône dans l'exécutable Windows");
    }
}
