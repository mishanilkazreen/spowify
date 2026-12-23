const paths = {
  home: "M4 9.5 10 4l6 5.5V16H4zM8.5 16v-4h3v4",
  search: "M8.8 14.1a5.3 5.3 0 1 0 0-10.6 5.3 5.3 0 0 0 0 10.6zM12.8 12.8 16.5 16.5",
  library: "M4 4v12M8 4v12M12 4.5l4 11",
  saved: "M5.5 3.5h9v13L10 13l-4.5 3.5z",
  album: "M3.5 6.5h10v10h-10zM6.5 3.5h10v10",
  artist: "M10 10a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM4.5 16.5c.6-3 2.800-4 5.500-4s4.900 1 5.500 4",
  playlist: "M3.5 5h13M3.5 10h13M3.5 15h7",
  settings: "M3.5 6h7M14.500 6h2M3.500 14h2M9.500 14h7M12.500 4v4M7.500 12v4",
  play: "M6.500 4.500 15.500 10l-9 5.500z",
  pause: "M7 4.500v11M13 4.500v11",
  previous: "M5 5v10M15.500 5 8 10l7.500 5z",
  next: "M15 5v10M4.500 5 12 10l-7.500 5z",
  shuffle: "M3 6h3l7 8h4M3 14h3l7-8h4M15 4l2 2-2 2M15 12l2 2-2 2",
  repeat: "M5 13V7h11M14 5l2 2-2 2M15 7v6H4M6 11l-2 2 2 2",
  volume: "M3.500 8h3L10 5v10l-3.500-3h-3zM13 7.500q2 2.500 0 5M15 5.500q3.500 4.500 0 9",
  queue: "M3.500 5h13M3.500 10h8M3.500 15h8M15 10v6M12 13h6",
  devices: "M3 4.500h11v8H3zM6 16h5M15.500 9h2v7h-2z",
  close: "M5.500 5.500l9 9M14.500 5.500l-9 9",
  more: "M4.500 10h1M9.500 10h1M14.500 10h1",
  grip: "M7 6h6M7 10h6M7 14h6",
  external: "M11 4h5v5M16 4l-7 7M14 12v4H4V6h4",
  plus: "M10 4v12M4 10h12",
  edit: "M4 16l.800-3.500L13 4.300l2.700 2.700-8.200 8.200z",
  back: "M12 5l-5 5 5 5",
  forward: "M8 5l5 5-5 5",
  pin: "M7 3h6l-1 5 3 3H5l3-3zM10 11v6",
  collapse: "M4 4v12M15 5l-5 5 5 5",
  expand: "M4 4v12M10 5l5 5-5 5",
};

export type IconName = keyof typeof paths;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg
      className="icon"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={paths[name]} />
    </svg>
  );
}
