from tasks import store


def test_add_then_load(tmp_path, monkeypatch):
    monkeypatch.setenv("TASKS_FILE", str(tmp_path / "tasks.json"))
    store.add("water the plants")
    assert store.load() == [{"id": 1, "title": "water the plants", "done": False}]
