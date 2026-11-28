use std::{
    fs::{self, File},
    io::{self, Write},
};

use camel::comic::{ComicError, ComicSource};

#[test]
fn directory_pages_are_sorted_and_read_without_copies() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("page10.JPG"), b"ten").unwrap();
    fs::write(dir.path().join("page2.png"), b"two").unwrap();
    fs::write(dir.path().join("notes.txt"), b"ignore").unwrap();
    let mut source = ComicSource::open(dir.path()).unwrap();
    assert_eq!(
        source
            .pages()
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["page2.png", "page10.JPG"]
    );
    assert_eq!(source.read_page(0).unwrap(), b"two");
    assert_eq!(source.read_page(1).unwrap(), b"ten");
    assert!(matches!(source.read_page(2), Err(ComicError::PageIndex(2))));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn cbz_reads_sorted_members_with_no_extracted_images() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("comic.cbz");
    let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
    for (name, data) in [
        ("folder/10.jpg", b"ten".as_slice()),
        ("folder/2.jpg", b"two".as_slice()),
        ("readme.txt", b"skip".as_slice()),
    ] {
        writer
            .start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
    let mut source = ComicSource::open(&path).unwrap();
    assert_eq!(
        source
            .pages()
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["folder/2.jpg", "folder/10.jpg"]
    );
    assert_eq!(source.read_page(0).unwrap(), b"two");
    assert_eq!(source.read_page(1).unwrap(), b"ten");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn in_memory_zip_reads_like_a_file_and_unknown_kinds_are_rejected() {
    let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    for (name, data) in [("b/10.png", b"ten".as_slice()), ("b/9.png", b"nine")] {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    let bytes = writer.finish().unwrap().into_inner();
    let mut source = ComicSource::from_reader("Book.CBZ", io::Cursor::new(bytes)).unwrap();
    assert_eq!(source.pages()[0].name, "b/9.png");
    assert_eq!(source.read_page(1).unwrap(), b"ten");
    assert!(matches!(
        ComicSource::from_reader("book.pdf", io::Cursor::new(Vec::new())),
        Err(ComicError::Unsupported(_))
    ));
}
