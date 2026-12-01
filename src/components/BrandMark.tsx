import mark from "../assets/crimsonrun-logo.webp";

/** The horizontal CrimsonRun wordmark. */
export function BrandMark(props: { class?: string }) {
  return (
    <img
      class={props.class}
      src={mark}
      width={920}
      height={352}
      alt="CrimsonRun"
      draggable={false}
    />
  );
}
