use crate::text::Result;
use std::path::Path;

const NAME: &str = "sun/nio/fs/WindowsFileStore";
const POSIX: &str = "java.nio.file.attribute.PosixFileAttributeView";

#[derive(Default)]
struct Class {
    pool: Vec<Vec<u8>>,
    methods: Vec<Vec<u8>>,
}

impl Class {
    fn add(&mut self, entry: Vec<u8>) -> u16 {
        let at = self.pool.iter().position(|e| *e == entry).unwrap_or_else(|| {
            self.pool.push(entry);
            self.pool.len() - 1
        });
        at as u16 + 1
    }
    fn text(&mut self, s: &str) -> u16 {
        self.add([&[1][..], &(s.len() as u16).to_be_bytes(), s.as_bytes()].concat())
    }
    fn named(&mut self, tag: u8, s: &str) -> [u8; 2] {
        let t = self.text(s);
        self.add([&[tag][..], &t.to_be_bytes()].concat()).to_be_bytes()
    }
    fn class(&mut self, s: &str) -> [u8; 2] {
        self.named(7, s)
    }
    fn string(&mut self, s: &str) -> [u8; 2] {
        self.named(8, s)
    }
    fn call(&mut self, class: &str, name: &str, kind: &str) -> [u8; 2] {
        let (class, name, kind) = (self.class(class), self.text(name), self.text(kind));
        let both = self.add([&[12][..], &name.to_be_bytes(), &kind.to_be_bytes()].concat());
        self.add([&[10][..], &class, &both.to_be_bytes()].concat()).to_be_bytes()
    }
    fn method(&mut self, access: u16, name: &str, kind: &str, code: &[u8]) {
        let (name, kind, attribute) = (self.text(name), self.text(kind), self.text("Code"));
        let mut m = vec![];
        for v in [access, name, kind, 1, attribute] { m.extend(v.to_be_bytes()); }
        m.extend((code.len() as u32 + 12).to_be_bytes());
        m.extend([0, 4, 0, 4]);
        m.extend((code.len() as u32).to_be_bytes());
        m.extend(code);
        m.extend([0; 4]);
        self.methods.push(m);
    }
}

fn store() -> Vec<u8> {
    const PUBLIC: u16 = 1;
    const STATIC: u16 = 8;
    let mut c = Class::default();
    let (this, parent) = (c.class(NAME), c.class("java/nio/file/FileStore"));
    let [a, b] = c.call("java/nio/file/FileStore", "<init>", "()V");
    c.method(0, "<init>", "()V", &[0x2a, 0xb7, a, b, 0xb1]);
    let [d, e] = c.call(NAME, "<init>", "()V");
    let made = [0xbb, this[0], this[1], 0x59, 0xb7, d, e, 0xb0];
    c.method(STATIC, "create", &format!("(Ljava/lang/String;Z)L{NAME};"), &made);
    c.method(STATIC, "create", &format!("(Lsun/nio/fs/WindowsPath;)L{NAME};"), &made);
    for (name, value) in [("name", "LocalChunk"), ("type", "NTFS"), ("toString", "LocalChunk")] {
        let [a, b] = c.string(value);
        c.method(PUBLIC, name, "()Ljava/lang/String;", &[0x13, a, b, 0xb0]);
    }
    c.method(PUBLIC, "isReadOnly", "()Z", &[0x03, 0xac]);
    c.method(PUBLIC, "hashCode", "()I", &[0x03, 0xac]);
    c.method(PUBLIC, "equals", "(Ljava/lang/Object;)Z", &[0x2b, 0xc1, this[0], this[1], 0xac]);
    c.method(PUBLIC, "getBlockSize", "()J", &[0x11, 0x10, 0x00, 0x85, 0xad]);
    let ([a, b], [d, e], [f, g]) = (c.string("localchunk.place"), c.call("java/lang/Long", "getLong", "(Ljava/lang/String;J)Ljava/lang/Long;"), c.call("java/lang/Long", "longValue", "()J"));
    for name in ["getTotalSpace", "getUsableSpace", "getUnallocatedSpace"] {
        c.method(PUBLIC, name, "()J", &[0x13, a, b, 0x09, 0xb8, d, e, 0xb6, f, g, 0xad]);
    }
    let [q, r] = c.call("java/lang/String", "equals", "(Ljava/lang/Object;)Z");
    let [a, b] = c.string("posix");
    c.method(PUBLIC, "supportsFileAttributeView", "(Ljava/lang/String;)Z", &[0x13, a, b, 0x2b, 0xb6, q, r, 0x04, 0x82, 0xac]);
    let ([a, b], [d, e]) = (c.string(POSIX), c.call("java/lang/Class", "getName", "()Ljava/lang/String;"));
    c.method(PUBLIC, "supportsFileAttributeView", "(Ljava/lang/Class;)Z", &[0x13, a, b, 0x2b, 0xb6, d, e, 0xb6, q, r, 0x04, 0x82, 0xac]);
    c.method(PUBLIC, "getFileStoreAttributeView", "(Ljava/lang/Class;)Ljava/nio/file/attribute/FileStoreAttributeView;", &[0x01, 0xb0]);
    c.method(PUBLIC, "getAttribute", "(Ljava/lang/String;)Ljava/lang/Object;", &[0x01, 0xb0]);
    let mut out = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52];
    out.extend((c.pool.len() as u16 + 1).to_be_bytes());
    out.extend(c.pool.concat());
    out.extend([0, 0x20]);
    out.extend(this);
    out.extend(parent);
    out.extend([0; 4]);
    out.extend((c.methods.len() as u16).to_be_bytes());
    out.extend(c.methods.concat());
    out.extend([0, 0]);
    out
}

pub fn jvm(java: u32, dir: &Path, free: u64) -> Result<Vec<String>> {
    let root = dir.join("disque");
    let (file, bytes) = (root.join(format!("{NAME}.class")), store());
    if std::fs::read(&file).ok().as_ref() != Some(&bytes) { crate::fs_safe::write_atomic(&file, &bytes)?; }
    let patch = if java >= 9 { format!("--patch-module=java.base={}", root.display()) } else { format!("-Xbootclasspath/p:{}", root.display()) };
    Ok(vec![patch, format!("-Dlocalchunk.place={free}")])
}
