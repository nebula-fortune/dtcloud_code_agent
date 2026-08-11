import { Component, Fragment, type ErrorInfo, type ReactNode } from "react";

export interface ErrorBoundaryProps {
  children: ReactNode;
  fallback: (error: Error, reset: () => void) => ReactNode;
  name?: string;
  onError?: (error: Error, info: ErrorInfo, name?: string) => void;
}

interface State {
  error: Error | null;
  resetToken: number;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, State> {
  override state: State = { error: null, resetToken: 0 };

  static getDerivedStateFromError(error: Error): Partial<State> {
    return { error };
  }

  override componentDidCatch(error: Error, info: ErrorInfo) {
    this.props.onError?.(error, info, this.props.name);
  }

  reset = () => {
    this.setState((state) => ({ error: null, resetToken: state.resetToken + 1 }));
  };

  override render() {
    if (this.state.error) return this.props.fallback(this.state.error, this.reset);
    return <Fragment key={this.state.resetToken}>{this.props.children}</Fragment>;
  }
}
