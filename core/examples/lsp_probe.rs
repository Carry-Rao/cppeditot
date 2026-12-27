use std::path::PathBuf;
use std::time::Duration;

use cppeditor_core::compiler::detect_compilers;
use cppeditor_core::lsp::{detect_clangd, file_uri, start_lsp, LspEvent};

#[tokio::main]
async fn main() {
    let compiler = detect_compilers(&[], &[], &[])
        .into_iter()
        .find(|c| c.family == cppeditor_core::model::CompilerFamily::Gcc)
        .expect("g++");
    let clangd = detect_clangd(&[]);
    println!(
        "compiler={} clangd={:?}",
        compiler.path,
        clangd
            .iter()
            .map(|c| (&c.path, &c.version))
            .collect::<Vec<_>>()
    );
    let Some(clangd) = clangd.first() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let src = root.join("main.cpp");
    let source = "#include <vector>\nint main() {\n    std::vector<int> v;\n    int unused = 0;\n    v.push_back(1);\n    return 0;\n}\n";
    std::fs::write(&src, source).unwrap();
    let cache = tmp.path().join("cache");
    let client = start_lsp(
        &PathBuf::from(&clangd.path),
        &root,
        &PathBuf::from(&compiler.path),
        "c++20",
        "standard",
        &cache,
    )
    .await
    .expect("start lsp");
    let mut events = client.subscribe();
    let uri = file_uri(&src);
    client.did_open(&uri, "cpp", source, 1).await.unwrap();
    let diag = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match events.recv().await {
                Ok(LspEvent::Diagnostics {
                    diagnostics,
                    version,
                    ..
                }) if !diagnostics.is_empty() => return Some((diagnostics, version)),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    })
    .await;
    println!(
        "diag={:?}",
        diag.as_ref().map(|d| d.as_ref().map(|(ds, v)| (
            ds.len(),
            ds.iter()
                .map(|d| (d.severity, d.code.clone(), d.message.clone()))
                .collect::<Vec<_>>(),
            v
        )))
    );
    let incomplete = "#include <vector>\nint main() {\n    std::vector<int> v;\n    v.\n}\n";
    client.did_change(&uri, incomplete, 2).await.unwrap();
    let completion =
        tokio::time::timeout(Duration::from_secs(20), client.completion(&uri, 3, 6)).await;
    match completion {
        Ok(Ok(result)) => {
            println!(
                "completion incomplete={} count={}",
                result.incomplete,
                result.items.len()
            );
            for item in result.items.iter().take(12) {
                println!(
                    "  {} kind={:?} detail={:?} format={:?} edit={:?}",
                    item.label,
                    item.kind,
                    item.detail,
                    item.insert_text_format,
                    item.text_edit.as_ref().map(|e| &e.range)
                );
            }
        }
        Ok(Err(e)) => println!("completion error: {e}"),
        Err(_) => println!("completion timeout"),
    }
    client.stop().await;
    println!("done");
}
