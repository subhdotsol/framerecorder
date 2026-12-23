import { Editing } from "@/components/editing/editing";
import { Faq } from "@/components/faq";
import { Hero } from "@/components/hero";
import { HowItWorks } from "@/components/how-it-works";
import { MoreFeatures } from "@/components/more-features";
import { Privacy } from "@/components/privacy";
import { SiteFooter } from "@/components/site-footer";
import { SiteNav } from "@/components/site-nav";
import { Speed } from "@/components/speed";

export default function Home() {
  return (
    <>
      <SiteNav />
      <main className="flex-1">
        <Hero />
        <HowItWorks />
        <Editing />
        <Speed />
        <Privacy />
        <MoreFeatures />
        <Faq />
      </main>
      <SiteFooter />
    </>
  );
}
