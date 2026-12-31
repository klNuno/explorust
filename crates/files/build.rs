#[path = "../exe-resource.rs"]
mod exe_resource;

fn main() {
    exe_resource::embed("explorust-open", "explorust File Explorer", "explorust-small.ico", "");
}
