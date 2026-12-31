# What should I work on today?

@query tasks = collection="Tasks" status!="done" sort=-priority

@py
print(f"Open tasks: {len(tasks)}")
for task in tasks:
    print(f"- {task['title']}")
@end
