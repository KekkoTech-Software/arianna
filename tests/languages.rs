// SPDX-License-Identifier: GPL-2.0-only
// Copyright (c) 2026 KekkoTech Softwares
//
// languages.rs — a small project for each language, and what has to be found in it.

use arianna::Project;

#[track_caller]
fn who(project: &Project, name: &str, expected: &str) {
    assert_eq!(project.who(name).as_deref().unwrap_or("not found\n"), expected);
}

#[test]
fn c() {
    let project = Project::new(&[
        ("inc/net.h", "#pragma once\nint net_send(const char *data);\nextern int net_count;\n#define NET_MAX 10\nenum mode { FAST, SLOW };\n"),
        ("src/net.c", "#include <net.h>\nint net_count = 0;\nstatic int check(int n) { return n < NET_MAX; }\n\
            int net_send(const char *data)\n{\n\tnet_count++;\n\treturn check(1); /* check(2) */\n}\n"),
        ("src/main.c", "#include \"../inc/net.h\"\nstatic int check(void) { return FAST; }\nMODULE_LICENSE(\"GPL\");\n\
            struct ops { int (*send)(const char *); };\nstatic struct ops ops = { .send = net_send };\n\
            int main(void)\n{\n#ifdef A\n\tif (net_count) {\n#else\n\tif (check()) {\n#endif\n\t\tnet_send(\"net_count {\");\n\t}\n\treturn 0;\n}\nint last(void) { return NET_MAX; }\n"),
    ]);
    who(&project, "net_send", "net_send  src/net.c:4\n  main  src/main.c:13\n  ops  src/main.c:5\n");
    who(&project, "net_count", "net_count  src/net.c:2\n  main  src/main.c:9\n  net_send  src/net.c:6\n");
    who(&project, "check", "check  src/main.c:2\n  main  src/main.c:11\ncheck  src/net.c:3\n  net_send  src/net.c:7\n");
    who(&project, "NET_MAX", "NET_MAX  inc/net.h:4\n  check  src/net.c:3\n  last  src/main.c:17\n");
    who(&project, "FAST", "mode::FAST  inc/net.h:5\n  check  src/main.c:2\n");
    assert_eq!(project.files(Some("inc/net.h")).unwrap(),
        "inc/net.h\n  used by src/main.c: NET_MAX, mode::FAST\n  used by src/net.c: NET_MAX\n");
}

#[test]
fn cpp() {
    let project = Project::new(&[
        ("shape.hpp", "namespace geo {\ntemplate <class T> class Box {\npublic:\n  Box(int w);\n  int area() const { return side(); }\n\
            private:\n  int side() const;\n  int w_;\n};\nclass Other { public: int area() { return 1'000; } };\n}\n"),
        ("shape.cpp", "#include \"shape.hpp\"\nusing namespace geo;\nBox::Box(int w) : w_{w}, x(0) { side(); }\nint Box::side() const { return w_; }\n"),
        ("main.cpp", "#include \"shape.hpp\"\nauto text = R\"(area() \" )\";\nint main() {\n  geo::Box<int> box(2);\n  return box.area();\n}\n"),
    ]);
    who(&project, "Box::area", "geo::Box::area  shape.hpp:5\n  main  main.cpp:5\n");
    who(&project, "Other::area", "geo::Other::area  shape.hpp:10\n  nothing found\n");
    who(&project, "side", "Box::side  shape.cpp:4\n  Box::Box  shape.cpp:3\n  geo::Box::area  shape.hpp:5\n");
}

#[test]
fn rust() {
    let project = Project::new(&[
        ("src/main.rs", "mod io;\nmod sys;\nuse io::{Disk, open as start};\nfn main() {\n    let d: Disk = start('\"');\n    d.read();\n    sys::halt();\n    say!();\n}\n"),
        ("src/io.rs", "pub struct Disk;\npub trait Read { fn read(&self); }\nimpl Read for Disk {\n    fn read(&self) { Self::seek(self) }\n}\n\
            impl Disk {\n    fn seek(&self) {}\n}\npub fn open(_: char) -> Disk { let open = r#\"open()\"#; drop(open); Disk }\n\
            macro_rules! say { () => { $crate::io::open('a') }; }\n"),
        ("src/sys/mod.rs", "mod cpu;\npub use cpu::stop as halt;\n"),
        ("src/sys/cpu.rs", "/* /* */ stop() */\npub fn stop() {}\n"),
    ]);
    who(&project, "Disk::read", "src::io::Disk::read  src/io.rs:4\n  src::main  src/main.rs:6\n  part of a trait: see also Read::read\n");
    who(&project, "seek", "src::io::Disk::seek  src/io.rs:7\n  src::io::Disk::read  src/io.rs:4\n");
    who(&project, "open", "src::io::open  src/io.rs:9\n  src::io::say  src/io.rs:10\n  src::main  src/main.rs:5\n");
    who(&project, "stop", "src::sys::cpu::stop  src/sys/cpu.rs:2\n  src::main  src/main.rs:7\n");
    who(&project, "say", "src::io::say  src/io.rs:10\n  src::main  src/main.rs:8\n");
}

#[test]
fn rust_crates() {
    let project = Project::new(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n"),
        ("a/Cargo.toml", "[package]\nversion = \"1.0.0\"\nname = \"my-lib\"\n[[bin]]\nname = \"no\"\n"),
        ("a/src/lib.rs", "pub mod disk;\n"),
        ("a/src/disk.rs", "pub fn read() {}\n"),
        ("c/Cargo.toml", "[package]\nname = \"long-name\"\n\n[lib]\nname = \"short\"\n"),
        ("c/src/lib.rs", "pub fn go() {}\n"),
        ("b/src/other.rs", "use short::go;\nfn f() {\n    go();\n}\n"),
        ("b/src/main.rs", "use my_lib::disk::read;\nfn main() {\n    read();\n    my_lib::disk::read();\n}\nmod other { fn read() {} }\n"),
    ]);
    who(&project, "disk::read", "a::src::disk::read  a/src/disk.rs:1\n  b::src::main  b/src/main.rs:3,4\n");
    who(&project, "go", "c::src::go  c/src/lib.rs:1\n  b::src::other::f  b/src/other.rs:3\n");
}

#[test]
fn assembly() {
    let project = Project::new(&[
        ("boot.s", ".global start\nstart: // entry\n    call entry\n    call helper\nstack_top:\n"),
        ("link.ld", "/* end */\nENTRY(start)\nSECTIONS { kernel_end = .; }\n"),
        ("main.rs", "global_asm!(\n    \"stub:\",\n    \"call entry\",\n);\nunsafe extern \"C\" {\n    static stack_top: u8;\n    static kernel_end: u8;\n    fn stub();\n}\n\
            #[unsafe(no_mangle)]\nextern \"C\" fn entry() {\n    let _ = &raw const stack_top;\n    let _ = &raw const kernel_end;\n    stub();\n}\nfn helper() {}\n"),
    ]);
    who(&project, "entry", "entry  main.rs:11\n  (top level)  main.rs:3\n  start  boot.s:3\n");
    who(&project, "helper", "helper  main.rs:16\n  nothing found\n"); // not exported
    who(&project, "stack_top", "stack_top  boot.s:5\n  entry  main.rs:12\n");
    who(&project, "stub", "stub  main.rs:2\n  entry  main.rs:14\n");
    who(&project, "start", "start  boot.s:2\n  (top level)  link.ld:2\n");
}

#[test]
fn java() {
    let project = Project::new(&[
        ("app/Main.java", "package app;\nimport app.db.Store;\npublic class Main {\n    static final int MAX = 3;\n    private final Store store = new Store();\n\
            \x20   public static void main(String[] args) throws Exception {\n        new Main().run();\n    }\n    void run() {\n        store.save(MAX);\n        Helper.log(\"save()\");\n    }\n}\n"),
        ("app/Helper.java", "package app;\nclass Helper {\n    static void log(String s) { save(s); }\n    private static void save(String s) {}\n}\n"),
        ("app/db/Store.java", "package app.db;\npublic class Store implements Saver {\n    @Override\n    public void save(int n) { }\n}\ninterface Saver { void save(int n); }\n"),
    ]);
    who(&project, "Store.save", "Store::save  app/db/Store.java:4\n  Main::run  app/Main.java:10\n");
    who(&project, "Helper.save", "Helper::save  app/Helper.java:4\n  Helper::log  app/Helper.java:3\n");
    who(&project, "log", "Helper::log  app/Helper.java:3\n  Main::run  app/Main.java:11\n");
    who(&project, "MAX", "Main::MAX  app/Main.java:4\n  Main::run  app/Main.java:10\n");
    who(&project, "run", "Main::run  app/Main.java:9\n  Main::main  app/Main.java:7  ?\n? = the type is not known, only the name is the same\n");
}

#[test]
fn python() {
    let project = Project::new(&[
        ("pkg/__init__.py", "from .core import run\n"),
        ("pkg/core.py", "import os.path\nLIMIT = 3\n\nclass Job:\n    def start(self):\n        return self.step()\n\n    def step(self): # run()\n        '''run()\n        '''\n        return f\"{helper(LIMIT)} run()\"\n\n\
            def helper(n):\n    return os.path.join(n)\n\ndef join(x):\n    core = x()\n    core.helper()\n\nasync def run(helper):\n    job = Job()\n    job.start()\n    helper\n"),
        ("main.py", "import pkg\nfrom pkg import run as go, core\nimport pkg.core as c\n\ngo(1)\npkg.run(\n    2)\ncore.helper(c.LIMIT)\n"),
    ]);
    who(&project, "helper", "pkg::core::helper  pkg/core.py:13\n  (top level)  main.py:8\n  pkg::core::Job::step  pkg/core.py:11\n");
    who(&project, "run", "pkg::core::run  pkg/core.py:20\n  (top level)  main.py:5,6\n");
    who(&project, "LIMIT", "pkg::core::LIMIT  pkg/core.py:2\n  (top level)  main.py:8\n  pkg::core::Job::step  pkg/core.py:11\n");
    who(&project, "Job.start", "pkg::core::Job::start  pkg/core.py:5\n  pkg::core::run  pkg/core.py:22\n");
    who(&project, "step", "pkg::core::Job::step  pkg/core.py:8\n  pkg::core::Job::start  pkg/core.py:6\n");
    who(&project, "join", "pkg::core::join  pkg/core.py:16\n  nothing found\n"); // os.path.join is another
}

#[test]
fn typescript() {
    let project = Project::new(&[
        ("src/api.ts", "export interface User { name: string }\nexport const load = async (id: number): Promise<User> => {\n  return fetchUser(id)\n}\n\
            function fetchUser(id: number): User { return { name: `${label(id)} label(` } }\nfunction label(n: number) { return /label(\\/)[/]/.test('') }\nexport default class Client {\n  private x = 1\n  get(id: number): User { return this.send(id) }\n  send = (id: number) => load(id)\n}\n"),
        ("src/index.ts", "export { load as fetchIt } from './api'\n"),
        ("src/app.tsx", "import Client, { type User } from './api.js'\nimport * as api from './api'\nimport { fetchIt } from '.'\nimport { useState } from 'react'\n\n\
            export function App({ user }: { user: User }) {\n  const client = new Client()\n  client.get(1)\n  fetchIt(2)\n  return <p>Don't {api.load(3)}</p>\n}\n"),
        ("src/old.js", "const { load } = require('./api')\nload(4)\nimport('./app')\n"),
    ]);
    who(&project, "load", "src::api::load  src/api.ts:2\n  (top level)  src/old.js:2\n  src::api::Client::send  src/api.ts:10\n  src::app::App  src/app.tsx:9,10\n");
    who(&project, "User", "src::api::User  src/api.ts:1\n  src::api::Client::get  src/api.ts:9\n  src::api::fetchUser  src/api.ts:5\n  src::api::load  src/api.ts:2\n  src::app::App  src/app.tsx:6\n");
    who(&project, "label", "src::api::label  src/api.ts:6\n  src::api::fetchUser  src/api.ts:5\n");
    who(&project, "Client.get", "src::api::Client::get  src/api.ts:9\n  src::app::App  src/app.tsx:8\n");
    who(&project, "send", "src::api::Client::send  src/api.ts:10\n  src::api::Client::get  src/api.ts:9\n");
    assert_eq!(project.files(Some("src/index.ts")).unwrap(),
        "src/index.ts\n  uses src/api.ts: src::api::load\n  used by src/app.tsx\n");
}

/// Half-written code is normal in an editor: any beginning of a file has to be read.
#[test]
fn cut_short() {
    let sources = [
        ("a.rs", "impl<T> A for B<T> { fn f(&self) -> [u8; 4] { r#\"x\"#; 'a'; |x| x.y::<u8>() } } use a::{b, c as d}; #[path = \"x\"] mod e; macro_rules! m { () => { $crate::a::b() } }"),
        ("a.cpp", "#include <a>\n#define X(a) \\\n a\ntemplate <class T> struct A : B<T> { A() : x{1}, y(2) {} ~A(); int f() const; }; enum class E { A = 1, B }; typedef int (*f)(int); R\"x(a)x\" 1'0"),
        ("A.java", "import static a.B.*; @X(a = {1}) class A<T> extends B { static int x = 1; <T> List<T> f(int a) throws B, C { \"\"\" è \"\"\"; } }"),
        ("a.py", "from ..a import (b as c,\n d)\nimport a.b as e\n@x\nclass A(B):\n  def f(self, a=1): return f'{a!r:>{b}} {{'\nx = lambda a, b: a"),
        ("a.ts", "import a, { b as c } from './d'; export * from './e'; export default async function f() {}\nclass A<T> { get x(): { a: 1 } { return `a${b`${c}`}è` } y = () => /[/]/g }; const { a: b } = require('./x')"),
        ("a.s", ".global è\nè: call f // x\n b 1f"),
        ("a.ld", "/* è */ a = .; ENTRY(b)"),
    ];
    for (path, source) in sources {
        for (end, _) in source.char_indices() {
            Project::new(&[(path, &source[..end])]).files(None);
            Project::new(&[(path, &source[end..])]).files(None);
        }
    }
}
