use json
use map

function test_parse_and_stringify()
    data = json.parse("\{\"name\": \"Piyush\", \"age\": 22\}")
    assert_eq(map.get(data, "name"), "Piyush")
    assert_eq(map.get(data, "age"), "22")
    assert_eq(json.stringify(data), "\{\"age\":\"22\",\"name\":\"Piyush\"\}")
end

function test_is_valid()
    assert(json.is_valid("[1, 2, 3]"))
    assert_eq(json.is_valid("\{bad json\}"), false)
end
