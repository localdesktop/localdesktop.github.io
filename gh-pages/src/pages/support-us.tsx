import Layout from "@theme/Layout";
import Heading from "@theme/Heading";
import Link from "@docusaurus/Link";
import config from "@site/docusaurus.config";
import BuyMeACoffee from "../components/buy-me-a-coffee";
import PixelIcon from "../components/pixel-icon";
import styles from "./support-us.module.css";

function SupportUs() {
  return (
    <Layout title="Support us" description="Help Local Desktop: star it on GitHub, contribute code, or buy the team a coffee.">
      <main className={`container ${styles.page}`}>
        <section className={styles.intro}>
          <p className="ld-label">Support us</p>
          <Heading as="h1">We need your support!</Heading>
          <p>
            Making Linux work on Android takes time, energy, and support. Your support helps us continue building and
            improving this open-source tool.
          </p>
        </section>

        <div className={styles.ways}>
          <Link className={`ld-panel ld-yellow ${styles.way}`} to={config.customFields.repositoryUrl as string}>
            <span className="ld-tile">
              <PixelIcon name="star" color="#08080a" />
            </span>
            <Heading as="h2">Star us on GitHub</Heading>
            <p>Stars help new people find Local Desktop, and keep us motivated.</p>
          </Link>
          <Link className={`ld-panel ld-purple ${styles.way}`} to="/docs/developer/building-the-app">
            <span className="ld-tile">
              <PixelIcon name="code" color="#08080a" />
            </span>
            <Heading as="h2">Join us as a developer</Heading>
            <p>Build the app, pick an issue, and send a pull request.</p>
          </Link>
        </div>

        <section className={styles.coffee}>
          <p className="ld-label">Or buy us a coffee</p>
          <div className={`ld-panel ${styles.frame}`}>
            <BuyMeACoffee />
          </div>
        </section>
      </main>
    </Layout>
  );
}

export default SupportUs;
