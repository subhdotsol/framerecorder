import { Avatar, Bar, Button, Icon, Row, Swap, Window, type Layout } from "@/stageshow/kit";

// The app being recorded. The same component is drawn twice: live on the
// desktop, and small inside the editor's preview.

const INVOICES = [
  { name: "Halden Studio", due: "Due 9 January", amount: "$860" },
  { name: "Northwind", due: "Due 14 January", amount: "$2,400" },
  { name: "Juniper Labs", due: "Due 20 January", amount: "$1,150" },
];

export function InvoicesApp({
  layout,
  picked,
  sent,
  live,
}: {
  layout: Layout;
  picked: boolean;
  sent: boolean;
  /** The one the cursor can reach. */
  live?: boolean;
}) {
  const open = INVOICES[picked ? 1 : 0];
  const target = (name: string) => (live ? { "data-target": name } : {});
  const list = (
    <div className="fr-list">
      {INVOICES.map((invoice, i) => (
        <div key={invoice.name} className="fr-list__slot" {...target(`row-${i}`)}>
          <Row
            lead={<Avatar name={invoice.name} size={30} />}
            title={invoice.name}
            subtitle={invoice.due}
            meta={invoice.amount}
            selected={(picked ? 1 : 0) === i}
          />
        </div>
      ))}
      {layout === "wide" &&
        [118, 92, 130, 104, 122, 96].map((w, i) => (
          <div key={i} className="fr-list__slot">
            <Row
              lead={<Avatar plain size={30} />}
              title={<Bar w={w} h={8} tone={2} />}
              subtitle={<Bar w={w - 34} h={7} tone={1} />}
              meta={<Bar w={36} h={7} tone={1} />}
            />
          </div>
        ))}
    </div>
  );
  const detail = (
    <div className="fr-detail">
      <div className="fr-detail__name">
        <Swap id={open.name}>{open.name}</Swap>
      </div>
      <div className="fr-detail__amount">
        <Swap id={open.amount}>{open.amount}</Swap>
      </div>
      <div className="fr-detail__action">
        <Button
          variant="primary"
          size="large"
          icon={sent ? <Icon name="check" size={14} stroke={2} /> : undefined}
          {...target("send")}
        >
          {sent ? "Sent" : "Send invoice"}
        </Button>
      </div>
      <div className="fr-detail__lines">
        {[
          [150, 44],
          [118, 52],
          [164, 38],
          [96, 48],
        ].map(([a, b], i) => (
          <div key={i} className="fr-detail__line">
            <Bar w={a} h={8} tone={2} />
            <Bar w={b} h={8} tone={2} />
          </div>
        ))}
      </div>
    </div>
  );

  if (layout === "compact") {
    return (
      <Window title="Invoices" className="fr-app">
        {list}
        {detail}
      </Window>
    );
  }
  return (
    <Window
      title="Invoices"
      className="fr-app"
      sidebarWidth={170}
      sidebar={
        <div className="fr-side">
          {[72, 58, 84, 64, 76].map((w, i) => (
            <div key={i} className="fr-side__item" data-on={i === 1 || undefined}>
              <Bar w={14} h={14} r={4} tone={i === 1 ? 5 : 3} />
              <Bar w={w} h={8} tone={i === 1 ? 5 : 3} />
            </div>
          ))}
        </div>
      }
    >
      <div className="fr-columns">
        {list}
        {detail}
      </div>
    </Window>
  );
}
