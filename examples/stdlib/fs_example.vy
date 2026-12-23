# Writes and reads a file inside the program folder (the fs sandbox).
# Paths outside the program folder are rejected.
use fs

fs.write_text("veyxon_fs_example.txt", "Hello from VEYXON fs!")
show fs.exists("veyxon_fs_example.txt")
show fs.read_text("veyxon_fs_example.txt")
show fs.size("veyxon_fs_example.txt")
