import Document from "unvite:solid/document";
import ErrorBoundary from "unvite:solid/error-boundary";

// Both sides render it: the browser finds the elements of the server by their place in it.
export default function Root(props) {
  return (
    <ErrorBoundary>
      <Document>
        <ErrorBoundary>
          <props.app />
        </ErrorBoundary>
      </Document>
    </ErrorBoundary>
  );
}
