# M7.6 Heavy Native Benchmark: String Interpolation, Concatenation, UTF-8 Length & Equality
use string

var chars_total: i32 = 0
var hits: i32 = 0
var sample = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_veyxon_runtime"

var i: i32 = 0
while i < 80000
    chars_total = (chars_total + string.length(sample)) % 10000000
    var tag = "k_{i}"
    var line = "vy:" + tag
    if string.length(line) > 5
        hits = hits + 1
    end
    if tag == "k_40000"
        hits = hits + 1000
    end
    if i % 10 == 0
        var u = string.upper(tag)
        if string.contains(u, "K_500")
            hits = hits + 1
        end
    end
    i = i + 1
end

show chars_total
show hits
