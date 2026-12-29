export function TrustHelp(props: { cwd: string; open(cwd: string): void }) {
  return (
    <>
      Run <code>claude</code> here to review folder trust. If you accept, exit
      Claude and retry the task.
      <button
        type="button"
        class="agent-more"
        title={props.cwd}
        onClick={() => props.open(props.cwd)}
      >
        Open terminal here
      </button>
    </>
  );
}
