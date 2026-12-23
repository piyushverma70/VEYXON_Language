# VEYXON v1.2: structs + methods

struct Point
    x: i32
    y: i32
    function sum(self)
        return self.x + self.y
    end
end

var p = Point(3, 4)
show p.x
show p.sum()
p.x = 10
show p.sum()
