# 今天先做什么？

@query tasks = collection="任务" status!="done" sort=-priority

@py
print(f"还有 {len(tasks)} 项待办")
for task in tasks:
    print(f"- {task['title']}")
@end
