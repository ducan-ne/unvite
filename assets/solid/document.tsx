import { HydrationScript } from "@solidjs/web";

export default function Document(props) {
  return (
    <html lang="en">
      <head>
        <meta charset="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1.0" />
        <HydrationScript />
      </head>
      <body>{props.children}</body>
    </html>
  );
}
