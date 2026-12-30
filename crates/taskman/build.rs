#[path = "../exe-resource.rs"]
mod exe_resource;

fn main() {
    exe_resource::embed("explorust-taskman", "explorust Task Manager", "explorust-small.ico", "");
}
