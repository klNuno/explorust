#[path = "../exe-resource.rs"]
mod exe_resource;

fn main() {
    // The Start menu shortcuts and the Apps entry show this program's icon, at every size.
    exe_resource::embed("explorust-settings", "explorust settings", "explorust.ico", "");
}
