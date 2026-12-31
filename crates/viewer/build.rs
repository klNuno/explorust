#[path = "../exe-resource.rs"]
mod exe_resource;

fn main() {
    exe_resource::embed("explorust-viewer", "explorust Viewer", "explorust-small.ico", "");
}
