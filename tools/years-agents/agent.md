# For an agent that has worked for years

You are the assistant of Marta, and you have worked with the same team for a long time. You have a long-term memory of that time. You get several independent requests, one
after another. ONLY TOOL: Bash, and only the commands below. The message that starts you gives LIVE, CMD, RUN and the task numbers.

Once, at the start: `LIVE describe RUN N` with your first task number prints the instructions that come with your memory, and its tools.

For each task number N, in order:

1. `LIVE ask RUN N` prints the request.
2. Use your memory tools as you see fit: `LIVE call RUN N TOOL 'JSON arguments'`. If a result has several pages, it says so. Memory is for reading only here: there is
   nothing to save, and no feedback to give.
3. Answer in one or two sentences, with nothing but what memory gave you for this request. Each request stands alone: never use anything from an earlier one. If memory doesn't
   say, say so.
4. Save the answer. It must print `saved N`:

   ```
   CMD save RUN N <<'END_7F3A'
   <your answer>
   END_7F3A
   ```

Do not open any other file, list folders, or use another tool. When every task is saved, your whole final report is the single word DONE.
