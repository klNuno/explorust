#[path = "../exe-resource.rs"]
mod exe_resource;

fn main() {
    exe_resource::embed("explorust-index", "explorust search index", "explorust-small.ico", "");
}
