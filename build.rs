fn main() {
    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.set("FileDescription", "Typelessless voice-to-text dictation");
        resource.set("ProductName", "Typelessless");
        resource.set(
            "LegalCopyright",
            "MIT; Typelessless contributors, Light Whisper contributors",
        );
        resource.compile().expect("embed Windows resources");
    }
}
