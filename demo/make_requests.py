"""Writes demo/requests.jsonl, and demo/llama-cpp/requests.jsonl with the expected tool calls added.

All requests are synthetic and the output never varies.
"""

import json
import random
from pathlib import Path

MODEL = "demo"
rng = random.Random(0)
requests = []
expected_calls = {}

CITIES = ["Pune", "Oslo", "Lima", "Cairo", "Osaka", "Quito", "Turin", "Perth", "Dakar", "Hanoi"]
NAMES = ["Asha", "Bruno", "Chen", "Dina", "Emeka", "Freya", "Goran", "Hana", "Ivan", "Jaya"]
JOBS = ["nurse", "welder", "pilot", "baker", "lawyer", "farmer", "tailor", "chemist"]


def add(kind, prompt, expect=None, stream=False, **options):
    body = {"model": MODEL, "messages": [{"role": "user", "content": prompt}], "max_tokens": 400}
    if stream:
        body["stream"] = True
    line = {"id": f"{kind}-{len(requests):03}", "body": body | options}
    if expect is not None:
        line["expect"] = expect
    requests.append(line)


def tool(name, description, properties):
    parameters = {
        "type": "object",
        "properties": properties,
        "required": list(properties),
        "additionalProperties": False,
    }
    function = {"name": name, "description": description, "parameters": parameters}
    return {"type": "function", "function": function}


TEXT, NUMBER = {"type": "string"}, {"type": "number"}
TOOLS = [
    tool("get_weather", "Get the current weather in a city", {"city": TEXT}),
    tool("convert_currency", "Convert money", {"amount": NUMBER, "from": TEXT, "to": TEXT}),
    tool("search_flights", "Find flights", {"origin": TEXT, "destination": TEXT}),
    tool("create_reminder", "Create a reminder", {"title": TEXT, "time": TEXT}),
]
PERSON = {
    "type": "object",
    "properties": {"name": TEXT, "age": {"type": "integer"}, "city": TEXT, "job": TEXT},
    "required": ["name", "age", "city", "job"],
    "additionalProperties": False,
}

# Tool calls. A few need no tool, so calling one is also a change in behaviour.
for i in range(200):
    a, b = rng.sample(CITIES, 2)
    amount, currency = rng.randrange(10, 900), rng.choice(["EUR", "INR", "JPY"])
    prompt = [
        f"What is the weather in {a} right now?",
        f"Convert {amount} USD to {currency}.",
        f"Find me a flight from {a} to {b}.",
        f"Remind me to call {rng.choice(NAMES)} at {rng.randrange(1, 12)} pm.",
        f"Thanks, that is all for today. {a} was lovely.",
    ][i % 5]
    add("tool", prompt, stream=i % 2 == 0, tools=TOOLS, tool_choice="auto", temperature=0.7)
    # The reminder's title and time can be worded in many right ways, so they are not checked.
    expected_calls[requests[-1]["id"]] = [
        [{"name": "get_weather", "arguments": {"city": a}}],
        [{"name": "convert_currency", "arguments": {"amount": amount, "from": "USD", "to": currency}}],
        [{"name": "search_flights", "arguments": {"origin": a, "destination": b}}],
        [{"name": "create_reminder"}],
        [],
    ][i % 5]

# Structured output.
for i in range(200):
    name, job, city = rng.choice(NAMES), rng.choice(JOBS), rng.choice(CITIES)
    prompt = f"Extract the person as JSON: {name}, {rng.randrange(18, 80)}, works as a {job} in {city}."
    schema = {"name": "person", "schema": PERSON}
    add("json", prompt, stream=i % 2 == 0, temperature=0.7,
        response_format={"type": "json_schema", "json_schema": schema})

# Exact answers.
for i in range(200):
    if i % 2:
        a, b = rng.randrange(10, 100), rng.randrange(10, 100)
        prompt, answer = f"What is {a} + {b}?", a + b
    else:
        a, b = rng.randrange(2, 10), rng.randrange(11, 30)
        prompt, answer = f"What is {a} times {b}?", a * b
    add("answer", prompt + " Reply with the number only.", expect=str(answer), temperature=0)

# Plain chat, which nothing can judge.
for i in range(50):
    topic = rng.choice(["tides", "yeast", "glaciers", "magnets", "compost", "rainbows"])
    add("chat", f"Explain {topic} to {rng.choice(NAMES)} in one sentence.", temperature=0.7)


def write(path, lines):
    text = "".join(json.dumps(line) + "\n" for line in lines)
    (Path(__file__).parent / path).write_bytes(text.encode())


write("requests.jsonl", requests)
for line in requests:
    if line["id"] in expected_calls:
        line["expect_tools"] = expected_calls[line["id"]]
write("llama-cpp/requests.jsonl", requests)
