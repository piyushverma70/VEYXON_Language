# M7.6 Benchmark A+B: Integer & Float Arithmetic + While/Range/Nested Loops + Break/Continue
use math

var acc: i32 = 0
var i: i32 = 0
while i < 80000
    i = i + 1
    if i % 7 == 0
        continue
    end
    if i == 79500
        break
    end
    acc = (acc + (i * 3) % 97) % 1000000
end

var grid: i32 = 0
for r in 1..300
    for c in 1..250
        grid = (grid + r * c) % 1000000
    end
end

var fsum: f64 = 0.0
var x: f64 = 1.0
var k: i32 = 1
while k <= 30000
    var val: f64 = math.sqrt(math.max(1.0, math.min(x, 64.0)))
    fsum = fsum + math.abs(val - 3.5)
    x = x + 1.0
    if x > 64.0
        x = 1.0
    end
    k = k + 1
end

show acc
show grid
show fsum > 60000.0
