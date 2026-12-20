import { Component, type ReactNode } from "react";

/** Without this, one render error leaves an empty window. */
export class ErrorBoundary extends Component<{ children: ReactNode }, { error: string | null }> {
  state = { error: null };
  static getDerivedStateFromError(e: unknown) {
    return { error: String(e) };
  }
  render() {
    if (this.state.error === null) return this.props.children;
    return (
      <main className="split settings">
        <section className="panel">
          <div className="status">
            <h1 className="well-title">Beamer hit a problem</h1>
            <p className="well-line" role="alert">{this.state.error}</p>
            <p className="well-line">Reloading stops a running share or download. Received files stay, and a download can be resumed from its ticket.</p>
          </div>
          <div><button type="button" className="btn btn--primary" onClick={() => location.reload()}>Reload</button></div>
        </section>
      </main>
    );
  }
}
