# M7.6 Benchmark D: String Concat, Interpolation, UTF-8, Length, Case & Equality
use string

var ascii_count: i32 = 0
var utf8_count: i32 = 0
var match_hits: i32 = 0

var i: i32 = 0
while i < 6000
    var tag = "item"
    var msg = "{tag}-{i}"
    var joined = "vy-" + msg
    var up = string.upper(joined)
    var lo = string.lower(up)
    ascii_count = ascii_count + string.length(lo)

    var uni = "नमस्ते-{i}"
    utf8_count = utf8_count + string.length(uni)

    if string.contains(lo, "item-12")
        match_hits = match_hits + 1
    end
    if lo == "vy-item-500"
        match_hits = match_hits + 1000
    end
    i = i + 1
end

show ascii_count
show utf8_count
show match_hits
